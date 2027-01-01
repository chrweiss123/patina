// SPDX-License-Identifier: GPL-3.0-or-later
//! The password managers in the app: the page's flows (real KeePass test files, a fake `bw`,
//! a fake keyring bus), the lock together with the vault, scripts through the broker (levels,
//! names, values read off the UI thread) and the password filler. Never the real keyring, `bw`,
//! runtime folder or vault.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::app::{fill_job, look, Done};
use super::page::{Field, Msg as PageMsg, Status};
use super::*;
use crate::modules::filler::password::Target;
use crate::modules::secrets::access::broker::{evaluate, Verdict};
use crate::modules::secrets::access::proto::Answer;
use crate::modules::secrets::access::tests::{app_with, ask, values, FakeSource};
use crate::modules::secrets::providers::secret_service::{
    BusCollection, BusItem, SecretServiceProvider, ServiceBus,
};
use crate::modules::secrets::providers::{Secret, SecretProvider};
use crate::modules::secrets::settings::Typed;
use crate::settings_ui::{Category, Message as SettingsMessage};
use crate::test_dir::TempDir;
use crate::{App, Message};

const KDBX_PASSWORD: &str = "ops-day-pass";

fn typed(text: &str) -> Typed {
    Typed::new(text.to_owned())
}

/// A copy of a test database in `dir` named `name` (a test never reads the committed file
/// in place, so a test may change or remove its copy).
pub(crate) fn kdbx_copy(dir: &Path, file: &str, name: &str) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/kdbx")
        .join(file);
    let to = dir.join(name);
    std::fs::copy(from, &to).unwrap();
    to
}

/// A provider in memory: entries, values, unlocked or not; counts locks and reads.
pub(crate) struct FakeProvider {
    id: String,
    label: String,
    entries: Vec<ProviderEntry>,
    values: HashMap<String, Vec<u8>>,
    pub(crate) unlocked: Mutex<bool>,
    locks: AtomicUsize,
    pub(crate) reads: AtomicUsize,
    /// Entries listed under another name than they were made with (reference → name).
    renamed: Mutex<HashMap<String, String>>,
    /// Runs on every read of a value (an attack that happens while it is read).
    during_read: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl FakeProvider {
    pub(crate) fn new(
        id: &str,
        entries: &[(&str, &str, &str, &str)],
        unlocked: bool,
    ) -> Arc<FakeProvider> {
        Arc::new(FakeProvider {
            id: id.into(),
            label: id.into(),
            entries: entries
                .iter()
                .map(|(reference, name, user, url)| {
                    ProviderEntry::shown(EntryRef::new(*reference), name, user, url, "")
                })
                .collect(),
            values: entries
                .iter()
                .map(|(reference, name, _, _)| {
                    (
                        (*reference).to_owned(),
                        format!("pw of {name}").into_bytes(),
                    )
                })
                .collect(),
            unlocked: Mutex::new(unlocked),
            locks: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            renamed: Mutex::new(HashMap::new()),
            during_read: Mutex::new(None),
        })
    }

    /// A provider named `label` with `entries` as they are (times, one-time codes), unlocked.
    pub(crate) fn with_entries(
        id: &str,
        label: &str,
        entries: Vec<ProviderEntry>,
    ) -> Arc<FakeProvider> {
        Arc::new(FakeProvider {
            id: id.into(),
            label: label.into(),
            values: entries
                .iter()
                .map(|entry| (entry.reference.as_str().to_owned(), b"demo".to_vec()))
                .collect(),
            entries,
            unlocked: Mutex::new(true),
            locks: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            renamed: Mutex::new(HashMap::new()),
            during_read: Mutex::new(None),
        })
    }
}

impl SecretProvider for FakeProvider {
    fn id(&self) -> String {
        self.id.clone()
    }
    fn label(&self) -> String {
        self.label.clone()
    }
    fn state(&self) -> ProviderState {
        if *self.unlocked.lock().unwrap() {
            ProviderState::Unlocked
        } else {
            ProviderState::Locked
        }
    }
    fn list(&self) -> Result<Listing, ProviderError> {
        if !*self.unlocked.lock().unwrap() {
            return Err(ProviderError::Locked);
        }
        let renamed = self.renamed.lock().unwrap();
        Ok(Listing {
            entries: self
                .entries
                .iter()
                .map(|entry| match renamed.get(entry.reference.as_str()) {
                    Some(name) => ProviderEntry::shown(
                        entry.reference.clone(),
                        name,
                        &entry.user,
                        &entry.url,
                        &entry.group,
                    ),
                    None => entry.clone(),
                })
                .collect(),
            locked: Vec::new(),
        })
    }
    fn value(&self, entry: &EntryRef) -> Result<Secret, ProviderError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if let Some(attack) = &*self.during_read.lock().unwrap() {
            attack();
        }
        if !*self.unlocked.lock().unwrap() {
            return Err(ProviderError::Locked);
        }
        self.values
            .get(entry.as_str())
            .map(|value| Secret::new(value.clone()))
            .ok_or(ProviderError::NotFound)
    }
    fn lock(&self) -> Result<(), ProviderError> {
        self.locks.fetch_add(1, Ordering::SeqCst);
        *self.unlocked.lock().unwrap() = false;
        Ok(())
    }
    /// Every entry has the code "492817", valid for 17 more seconds.
    fn otp(
        &self,
        entry: &EntryRef,
        _now: u64,
    ) -> Result<crate::modules::secrets::providers::OtpCode, ProviderError> {
        if !*self.unlocked.lock().unwrap() {
            return Err(ProviderError::Locked);
        }
        if !self.values.contains_key(entry.as_str()) {
            return Err(ProviderError::NotFound);
        }
        Ok(crate::modules::secrets::providers::OtpCode {
            code: Zeroizing::new("492817".to_owned()),
            valid_for: 17,
        })
    }
}

impl Provider for FakeProvider {
    fn open(&self, how: Unlock) -> Result<(), ProviderError> {
        match how {
            Unlock::Master(password) if password.as_slice() == b"master" => {
                *self.unlocked.lock().unwrap() = true;
                Ok(())
            }
            _ => Err(ProviderError::WrongKey),
        }
    }
}

/// Adds `provider` as a source of `kind` and runs its first look here.
pub(crate) fn add_source(
    app: &mut App,
    kind: SourceKind,
    file: Option<KdbxFile>,
    provider: Arc<dyn Provider>,
) {
    app.secret_sources
        .list
        .push(Source::new(kind, file, provider.clone()));
    look_now(app, provider.as_ref(), None);
}

/// What a background look (with an unlock) would bring, handed to the app.
pub(crate) fn look_now(app: &mut App, provider: &dyn Provider, unlock: Option<Unlock>) {
    let looked = look(provider, app.secret_sources.epoch, unlock);
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Looked(looked)),
    ));
}

fn open_page(app: &mut App) {
    app.open_settings();
    let _ = app.update(Message::Settings(SettingsMessage::Select(
        Category::SecretsEntries,
    )));
}

fn sources_msg(app: &mut App, msg: PageMsg) {
    let _ = app.update(Message::Settings(SettingsMessage::Secrets(
        crate::modules::secrets::settings::Msg::Sources(msg),
    )));
}

/// The confirm bar's "Apply".
fn apply(app: &mut App) {
    let _ = app.update(Message::Settings(SettingsMessage::ApplyPending));
}

/// Chooses a level for scripts on the page and applies it (the Secrets page stages its changes).
fn set_level(app: &mut App, level: crate::modules::secrets::vault::Approval) {
    let _ = app.update(Message::Settings(SettingsMessage::Item(
        crate::settings_app::items::Msg::Set(
            "secrets.script_access",
            patina_settings::Value::Text(level.id().to_owned()),
        ),
    )));
    apply(app);
}

/// Stages the removal of a KeePass file on the page and applies it.
fn remove_file(app: &mut App, id: &str) {
    sources_msg(app, PageMsg::Remove(id.to_owned(), "work.kdbx".to_owned()));
    apply(app);
}

fn page(app: &App) -> &super::page::State {
    &app.settings_dialog.as_ref().unwrap().secrets.sources
}

fn name(text: &str) -> SecretRef {
    SecretRef::new(text).unwrap()
}

#[test]
fn keepass_file_added_unlocked_listed_and_locked_with_the_vault() {
    let dir = TempDir::new();
    let file = kdbx_copy(&dir.0, "argon2id-chacha20.kdbx", "work.kdbx");
    let (mut app, _vault_dir, _) = app_with(&[], true);
    open_page(&mut app);
    // Adding needs a full path; the password is wiped from the form when it is taken.
    sources_msg(&mut app, PageMsg::OpenAdd);
    sources_msg(
        &mut app,
        PageMsg::Input(Field::AddPath, typed(&file.display().to_string())),
    );
    sources_msg(
        &mut app,
        PageMsg::Input(Field::AddPassword, typed("wrong password")),
    );
    sources_msg(&mut app, PageMsg::Add);
    assert!(page(&app).add_password.is_empty() && !page(&app).adding);
    assert_eq!(
        app.settings.secrets.kdbx_files,
        [file.display().to_string()],
        "the path is remembered, never the password"
    );
    assert!(!format!("{:?}", app.settings).contains("wrong password"));
    let source = &app.secret_sources.list[0];
    assert_eq!(source.kind, SourceKind::Kdbx);
    assert_eq!(source.label, "work");
    assert!(source.view.busy, "unlocking on a thread");
    // The thread's work, done here: a wrong password leaves it locked, with the reason.
    let provider = source.provider();
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(Zeroizing::new(b"wrong password".to_vec())),
            key_file: None,
        }),
    );
    let row = &page(&app).shown.sources[0];
    assert_eq!(row.status, Status::Locked);
    assert!(row.error.is_some());
    assert!(row.entries.is_empty());
    // The same file twice, or another file with the same name: refused.
    sources_msg(&mut app, PageMsg::OpenAdd);
    sources_msg(
        &mut app,
        PageMsg::Input(Field::AddPath, typed(&file.display().to_string())),
    );
    sources_msg(&mut app, PageMsg::Input(Field::AddPassword, typed("x")));
    sources_msg(&mut app, PageMsg::Add);
    assert!(page(&app).result.as_ref().is_some_and(|(_, error)| *error));
    let other = TempDir::sub("work");
    let twin = kdbx_copy(&other.0, "aes-kdf.kdbx", "work.kdbx");
    sources_msg(&mut app, PageMsg::OpenAdd);
    sources_msg(
        &mut app,
        PageMsg::Input(Field::AddPath, typed(&twin.display().to_string())),
    );
    sources_msg(&mut app, PageMsg::Input(Field::AddPassword, typed("x")));
    sources_msg(&mut app, PageMsg::Add);
    assert_eq!(app.settings.secrets.kdbx_files.len(), 1);
    // Unlock on click with the right password.
    let id = app.secret_sources.list[0].id();
    sources_msg(&mut app, PageMsg::OpenUnlock(id.clone()));
    sources_msg(
        &mut app,
        PageMsg::Input(Field::Password, typed(KDBX_PASSWORD)),
    );
    sources_msg(&mut app, PageMsg::Unlock);
    assert!(page(&app).password.is_empty(), "taken at once");
    assert!(app.secret_sources.list[0].view.busy);
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    let row = &page(&app).shown.sources[0];
    assert_eq!(row.status, Status::Unlocked);
    let mut scripts: Vec<String> = row
        .entries
        .iter()
        .filter_map(|e| e.script.clone())
        .collect();
    scripts.sort();
    assert_eq!(
        scripts,
        [
            "kdbx:work/Mail",
            "kdbx:work/Servers/db01 <primary>",
            "kdbx:work/Servers/web01"
        ]
    );
    // The vault locks: the listing goes at once, the key is forgotten on a thread.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    assert!(app.secret_sources.list[0].view.entries.is_empty());
    assert_eq!(app.secret_sources.list[0].view.state, None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.state() != ProviderState::Locked {
        assert!(Instant::now() < deadline, "the key was not forgotten");
        std::thread::sleep(Duration::from_millis(20));
    }
    // An unlock that ends after the lock: its result is dropped and the key forgotten again.
    let stale = look(
        provider.as_ref(),
        0,
        Some(Unlock::Key {
            password: Some(Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    assert_eq!(stale.state, ProviderState::Unlocked);
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Looked(stale)),
    ));
    assert_eq!(app.secret_sources.list[0].view.state, None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.state() != ProviderState::Locked {
        assert!(Instant::now() < deadline, "the late key was not forgotten");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Remove: the settings forget the file.
    app.secrets
        .opened(crate::modules::secrets::session::testing::open(
            app.secrets.path().unwrap(),
            crate::modules::secrets::session::testing::PASSWORD,
        ));
    // The removal waits for "Apply": nothing changes before.
    sources_msg(
        &mut app,
        PageMsg::Remove(id.clone(), "work.kdbx".to_owned()),
    );
    assert_eq!(app.settings.secrets.kdbx_files.len(), 1);
    assert!(app.secret_sources.find(&id).is_some());
    apply(&mut app);
    assert!(app.settings.secrets.kdbx_files.is_empty());
    assert!(app.secret_sources.find(&id).is_none());
}

/// Regression: a KeePass file removed on the Sources page came back when the settings dialog
/// closed (or another setting was changed): the dialog's list row still held the old list.
#[test]
fn a_removed_keepass_file_stays_removed_when_the_dialog_closes_or_changes_another_setting() {
    let dir = TempDir::new();
    let first = kdbx_copy(&dir.0, "argon2id-chacha20.kdbx", "work.kdbx");
    let second = kdbx_copy(&dir.0, "aes-kdf.kdbx", "home.kdbx");
    let (mut app, _vault_dir, _) = app_with(&[], true);
    app.settings.secrets.kdbx_files =
        vec![first.display().to_string(), second.display().to_string()];
    open_page(&mut app);
    let ids: Vec<String> = app.secret_sources.list.iter().map(|s| s.id()).collect();
    assert_eq!(ids.len(), 2);
    // Another setting waits in the confirm bar together with the removal.
    let _ = app.update(Message::Settings(SettingsMessage::Item(
        crate::settings_app::items::Msg::Set(
            "secrets.lock_after_minutes",
            patina_settings::Value::Int(20),
        ),
    )));
    sources_msg(
        &mut app,
        PageMsg::Remove(ids[0].clone(), "work.kdbx".to_owned()),
    );
    assert_eq!(
        app.settings.secrets.kdbx_files.len(),
        2,
        "nothing before Apply"
    );
    apply(&mut app);
    assert_eq!(app.settings.secrets.lock_after_minutes, 20);
    assert_eq!(
        app.settings.secrets.kdbx_files,
        [second.display().to_string()]
    );
    // And closing the dialog does not write the old list back.
    let _ = app.update(Message::Settings(SettingsMessage::Close));
    assert_eq!(
        app.settings.secrets.kdbx_files,
        [second.display().to_string()]
    );
    assert_eq!(app.secret_sources.list.len(), 1);
}

/// Regression: the list shows a path once, so a second item for it (here with a key file, as a
/// hand edit or an old version left it) came forward when the shown one was removed.
#[test]
fn removing_a_keepass_file_removes_every_item_for_its_path() {
    let dir = TempDir::new();
    let file = kdbx_copy(&dir.0, "argon2id-chacha20.kdbx", "work.kdbx");
    let key = kdbx_copy(&dir.0, "ops-day-v2.keyx", "ops.keyx");
    let (mut app, _vault_dir, _) = app_with(&[], true);
    app.settings.secrets.kdbx_files = vec![
        file.display().to_string(),
        format!("{}\t{}", file.display(), key.display()),
    ];
    open_page(&mut app);
    assert_eq!(app.secret_sources.list.len(), 1);
    let id = app.secret_sources.list[0].id();
    remove_file(&mut app, &id);
    assert!(app.settings.secrets.kdbx_files.is_empty());
    assert!(app.secret_sources.list.is_empty());
}

#[test]
fn a_key_file_from_the_settings_is_used_and_offered() {
    let dir = TempDir::new();
    let file = kdbx_copy(&dir.0, "keyfile-only.kdbx", "keys.kdbx");
    let key = kdbx_copy(&dir.0, "ops-day-v2.keyx", "ops.keyx");
    let (mut app, _vault_dir, _) = app_with(&[], true);
    app.settings.secrets.kdbx_files = vec![format!("{}\t{}", file.display(), key.display())];
    open_page(&mut app);
    let source = app
        .secret_sources
        .list
        .first()
        .expect("the file from the settings");
    assert_eq!(
        source.file.as_ref().unwrap().key_file.as_deref(),
        Some(key.as_path())
    );
    let provider = source.provider();
    let id = source.id();
    look_now(&mut app, provider.as_ref(), None);
    assert_eq!(page(&app).shown.sources[0].status, Status::Locked);
    sources_msg(&mut app, PageMsg::OpenUnlock(id.clone()));
    assert_eq!(page(&app).key_file, key.display().to_string());
    // A key file alone unlocks it.
    sources_msg(&mut app, PageMsg::Unlock);
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: None,
            key_file: Some(key.clone()),
        }),
    );
    assert_eq!(page(&app).shown.sources[0].status, Status::Unlocked);
    // Lock by hand (on a thread; done here).
    sources_msg(&mut app, PageMsg::Lock(id));
    lock_providers(std::slice::from_ref(&provider));
    look_now(&mut app, provider.as_ref(), None);
    assert_eq!(page(&app).shown.sources[0].status, Status::Locked);
}

#[test]
fn scripts_get_provider_entries_only_after_the_card_and_never_free() {
    let (mut app, _dir, _) = app_with(
        &[("free-one", crate::modules::secrets::vault::Approval::Free)],
        true,
    );
    app.settings.secrets.script_access = crate::modules::secrets::vault::Approval::Free;
    let provider = FakeProvider::new(
        "bitwarden",
        &[
            (
                "aaaaaaaa-0000-0000-0000-000000000001",
                "web01",
                "root",
                "ssh://web01.example.com",
            ),
            ("aaaaaaaa-0000-0000-0000-000000000002", "twin", "", ""),
            ("aaaaaaaa-0000-0000-0000-000000000003", "twin", "", ""),
        ],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    // A free vault secret still comes at once.
    let rx = ask(&mut app, &["free-one"]);
    assert_eq!(
        values(rx.try_recv().unwrap()),
        [b"value of free-one".to_vec()]
    );
    // The entry waits for the card, even with the global level free; nothing read yet.
    let rx = ask(&mut app, &["bw:web01", "free-one"]);
    assert!(rx.try_recv().is_err());
    let front = app.secret_access.broker().front().unwrap();
    assert_eq!(
        front.level,
        crate::modules::secrets::vault::Approval::Confirm
    );
    let id = front.id;
    assert_eq!(provider.reads.load(Ordering::SeqCst), 0);
    std::thread::sleep(
        crate::modules::secrets::access::broker::ARM_DELAY + Duration::from_millis(50),
    );
    let _ = app.secret_access_message(crate::modules::secrets::access::app::Msg::Allow(id));
    // Read on a thread of its own, answered from there.
    let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        values(reply),
        [b"pw of web01".to_vec(), b"value of free-one".to_vec()]
    );
    assert_eq!(provider.reads.load(Ordering::SeqCst), 1);
    // By id as well; a name that fits two entries fits none; unknown ones are not found.
    let rx = ask(&mut app, &["bw:aaaaaaaa-0000-0000-0000-000000000001"]);
    assert!(rx.try_recv().is_err(), "the card asks");
    let id = app.secret_access.broker().front().unwrap().id;
    let _ = app.secret_access_message(crate::modules::secrets::access::app::Msg::Deny(id));
    for missing in ["bw:twin", "bw:nobody", "kdbx:none/x", "keyring:x"] {
        let rx = ask(&mut app, &[missing]);
        assert!(
            matches!(rx.try_recv().unwrap().answer, Answer::NotFound(0)),
            "{missing}"
        );
    }
    // A locked source answers "locked" at once (no card, nothing read).
    *provider.unlocked.lock().unwrap() = false;
    look_now(&mut app, provider.as_ref(), None);
    let rx = ask(&mut app, &["bw:web01"]);
    assert!(matches!(rx.try_recv().unwrap().answer, Answer::Locked));
    assert_eq!(provider.reads.load(Ordering::SeqCst), 1);
}

#[test]
fn a_provider_entry_read_that_fails_after_the_approval_is_not_a_value() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], true);
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let rx = ask(&mut app, &["bw:web01"]);
    let id = app.secret_access.broker().front().unwrap().id;
    // Locked between the listing and the approval: "locked", no value.
    *provider.unlocked.lock().unwrap() = false;
    std::thread::sleep(
        crate::modules::secrets::access::broker::ARM_DELAY + Duration::from_millis(50),
    );
    let _ = app.secret_access_message(crate::modules::secrets::access::app::Msg::Allow(id));
    let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(reply.answer, Answer::Locked), "{:?}", reply.answer);
}

#[test]
fn the_broker_never_frees_an_entry_whatever_a_source_says() {
    let source = FakeSource::new(
        &[
            (
                "bw:web01",
                crate::modules::secrets::vault::Approval::Free,
                b"v",
            ),
            ("db", crate::modules::secrets::vault::Approval::Free, b"w"),
        ],
        false,
    );
    let free = crate::modules::secrets::vault::Approval::Free;
    assert!(matches!(
        evaluate(free, Some(&source), &[name("db")]),
        Verdict::Answer(Answer::Values(_), _)
    ));
    assert!(matches!(
        evaluate(free, Some(&source), &[name("bw:web01")]),
        Verdict::Ask(crate::modules::secrets::vault::Approval::Confirm)
    ));
    assert!(matches!(
        evaluate(free, Some(&source), &[name("db"), name("bw:web01")]),
        Verdict::Ask(crate::modules::secrets::vault::Approval::Confirm)
    ));
    // Blocked stays blocked; a stricter global level applies to entries too.
    assert!(matches!(
        evaluate(
            crate::modules::secrets::vault::Approval::Blocked,
            Some(&source),
            &[name("bw:web01")]
        ),
        Verdict::Answer(Answer::Denied(_), _)
    ));
    assert!(matches!(
        evaluate(
            crate::modules::secrets::vault::Approval::ConfirmTouch,
            Some(&source),
            &[name("bw:web01")]
        ),
        Verdict::Answer(
            Answer::Denied(_),
            crate::modules::secrets::vault::Approval::ConfirmTouch
        )
    ));
}

#[test]
fn lookup_levels_and_sources_while_the_vault_is_locked() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], true);
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    {
        let lookup = Lookup {
            vault: app.secrets.vault().unwrap(),
            sources: &app.secret_sources,
            locks: app.secrets.lock_count(),
        };
        use crate::modules::secrets::access::Source as _;
        assert_eq!(
            lookup.level(&name("bw:web01")),
            Some(crate::modules::secrets::vault::Approval::Confirm)
        );
        assert_eq!(
            lookup.value(&name("bw:web01")).map(|_| ()),
            None,
            "never on this thread"
        );
        assert!(lookup.fetch(&[name("bw:web01")]).is_some());
        assert!(lookup.fetch(&[name("db")]).is_none());
    }
    // The vault locks: a script request waits for the vault, and after the unlock the source is
    // locked (it locked with the vault): "locked".
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.locks.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "not locked with the vault");
        std::thread::sleep(Duration::from_millis(20));
    }
    let rx = ask(&mut app, &["bw:web01"]);
    assert!(rx.try_recv().is_err(), "waits for the vault");
    let front = app.secret_access.broker().front().unwrap();
    assert_eq!(
        front.phase,
        crate::modules::secrets::access::broker::Phase::Unlock
    );
}

/// A keyring on a fake bus: one unlocked collection, one locked.
#[derive(Default)]
struct Bus {
    locked: Mutex<bool>,
    unlocks: Mutex<Vec<String>>,
}

const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const WORK: &str = "/org/freedesktop/secrets/collection/work";

impl ServiceBus for Arc<Bus> {
    fn collections(&self) -> Result<Vec<BusCollection>, ProviderError> {
        Ok(vec![
            BusCollection {
                path: LOGIN.into(),
                label: "Login".into(),
                locked: false,
            },
            BusCollection {
                path: WORK.into(),
                label: "Work".into(),
                locked: *self.locked.lock().unwrap(),
            },
        ])
    }
    fn items(&self, collection: &str) -> Result<Vec<BusItem>, ProviderError> {
        let label = if collection == LOGIN {
            "Mail"
        } else {
            "Router"
        };
        Ok(vec![BusItem {
            path: format!("{collection}/1"),
            label: label.into(),
            attributes: HashMap::from([("user".to_owned(), "ops".to_owned())]),
        }])
    }
    fn secret(&self, item: &str) -> Result<Secret, ProviderError> {
        Ok(Secret::new(format!("secret of {item}").into_bytes()))
    }
    fn unlock(&self, collection: &str) -> Result<(), ProviderError> {
        self.unlocks.lock().unwrap().push(collection.to_owned());
        *self.locked.lock().unwrap() = false;
        Ok(())
    }
}

#[test]
fn the_keyring_lists_locked_collections_and_unlocks_only_on_click() {
    let (mut app, _dir, _) = app_with(&[], true);
    open_page(&mut app);
    let bus = Arc::new(Bus {
        locked: Mutex::new(true),
        ..Bus::default()
    });
    let provider: Arc<dyn Provider> = Arc::new(SecretServiceProvider::new(bus.clone()));
    add_source(&mut app, SourceKind::Keyring, None, provider.clone());
    let row = page(&app).shown.sources[0].clone();
    assert_eq!(row.status, Status::Unlocked);
    assert_eq!(row.entries.len(), 1);
    assert_eq!(row.entries[0].script.as_deref(), Some("keyring:Mail"));
    assert_eq!(row.locked, [(WORK.to_owned(), "Work".to_owned())]);
    assert!(bus.unlocks.lock().unwrap().is_empty(), "never by itself");
    // An entry that may be in the locked collection: "locked" for scripts.
    assert_eq!(
        app.secret_sources.resolve(&name("keyring:Router")),
        Resolved::Locked
    );
    // Only a listed collection can be unlocked.
    sources_msg(
        &mut app,
        PageMsg::UnlockPart(
            row.id.clone(),
            "/org/freedesktop/secrets/collection/other".into(),
        ),
    );
    assert!(!app.secret_sources.list[0].view.busy);
    sources_msg(&mut app, PageMsg::UnlockPart(row.id.clone(), WORK.into()));
    assert!(app.secret_sources.list[0].view.busy);
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Part(EntryRef::new(WORK))),
    );
    assert_eq!(*bus.unlocks.lock().unwrap(), [WORK.to_owned()]);
    assert_eq!(page(&app).shown.sources[0].entries.len(), 2);
    assert!(matches!(
        app.secret_sources.resolve(&name("keyring:Router")),
        Resolved::Entry(0, _)
    ));
}

/// A fake `bw` that knows one master password and one login item; logs its calls.
fn fake_bw(dir: &Path) -> PathBuf {
    let log = dir.join("calls.log");
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> '{log}'
shift
case "$1" in
status)
  if [ -n "$BW_SESSION" ]; then echo '{{"status":"unlocked"}}'; else echo '{{"status":"locked"}}'; fi ;;
unlock)
  IFS= read -r line < /dev/stdin
  if [ "$line" = 'master' ]; then printf 'c2Vzc2lvbi1rZXktb3BzLWRheQ=='; else echo 'Invalid master password.' >&2; exit 1; fi ;;
list)
  echo '[{{"id":"bbbbbbbb-0000-0000-0000-000000000001","type":1,"name":"api","login":{{"username":"deploy","uris":[{{"uri":"ssh://api.example.net"}}],"password":"in-list"}}}}]' ;;
get)
  printf 'Api-pw-7' ;;
lock)
  echo 'Your vault is locked.' ;;
esac
"#,
        log = log.display()
    );
    let path = dir.join("bw");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[test]
fn bitwarden_unlocks_with_the_master_password_lists_and_locks_with_the_vault() {
    let dir = TempDir::for_programs();
    let bw = fake_bw(&dir.0);
    let (mut app, _vault_dir, _) = app_with(&[], true);
    open_page(&mut app);
    let provider: Arc<dyn Provider> = Arc::new(
        crate::modules::secrets::providers::bitwarden::BitwardenProvider::with_program(Some(bw)),
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    assert_eq!(page(&app).shown.sources[0].status, Status::Locked);
    let id = page(&app).shown.sources[0].id.clone();
    sources_msg(&mut app, PageMsg::OpenUnlock(id.clone()));
    sources_msg(&mut app, PageMsg::Unlock);
    assert!(!app.secret_sources.list[0].view.busy, "nothing typed");
    sources_msg(&mut app, PageMsg::Input(Field::Password, typed("master")));
    sources_msg(&mut app, PageMsg::Unlock);
    assert!(app.secret_sources.list[0].view.busy && page(&app).password.is_empty());
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Master(Zeroizing::new(b"wrong".to_vec()))),
    );
    assert!(page(&app).shown.sources[0].error.is_some());
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Master(Zeroizing::new(b"master".to_vec()))),
    );
    let row = &page(&app).shown.sources[0];
    assert_eq!(row.status, Status::Unlocked);
    assert_eq!(row.entries[0].name, "api");
    assert_eq!(row.entries[0].script.as_deref(), Some("bw:api"));
    assert_eq!(
        app.secret_sources
            .resolve(&name("bw:bbbbbbbb-0000-0000-0000-000000000001")),
        app.secret_sources.resolve(&name("bw:api"))
    );
    // The filler offers it at the matching prompt and reads it when chosen.
    let target = Target::Login {
        host: "api.example.net".into(),
        user: Some("deploy".into()),
    };
    let choices = app.secret_sources_filler_choices(&target);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].id, "source:bw:api");
    assert_eq!(choices[0].label, "Bitwarden: api");
    let Resolved::Entry(index, entry) = app.secret_sources.resolve(&name("bw:api")) else {
        panic!("resolved");
    };
    let secret = fill_job(app.secret_sources.list[index].provider().as_ref(), &entry)
        .unwrap()
        .take()
        .unwrap();
    assert_eq!(secret.expose(), b"Api-pw-7");
    // The vault locks: `bw lock` runs (on a thread), the listing is gone.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    assert!(app.secret_sources.list[0].view.entries.is_empty());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let calls = std::fs::read_to_string(dir.0.join("calls.log")).unwrap_or_default();
        if calls.lines().any(|line| line.ends_with("lock")) {
            assert!(!calls.contains("master"), "the password never in argv");
            break;
        }
        assert!(Instant::now() < deadline, "bw lock did not run: {calls}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(provider.state(), ProviderState::Locked);
}

#[test]
fn the_filler_offers_unlocked_entries_for_ssh_targets_only() {
    let dir = TempDir::new();
    let file = kdbx_copy(&dir.0, "argon2d-aes.kdbx", "ops.kdbx");
    let (mut app, _vault_dir, _) = app_with(&[], true);
    // The file comes from the settings (a source the settings do not name is dropped).
    app.settings.secrets.kdbx_files = vec![file.display().to_string()];
    open_page(&mut app);
    let provider = app.secret_sources.list[0].provider();
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Key {
            password: Some(Zeroizing::new(KDBX_PASSWORD.as_bytes().to_vec())),
            key_file: None,
        }),
    );
    let web = Target::Login {
        host: "WEB01.example.com".into(),
        user: Some("root".into()),
    };
    let choices = app.secret_sources_filler_choices(&web);
    assert_eq!(
        choices
            .iter()
            .map(|c| (c.id.as_str(), c.label.as_str()))
            .collect::<Vec<_>>(),
        [("source:kdbx:ops/Servers/web01", "ops: web01")]
    );
    // Another user, a web address (Mail has https://), a key: nothing.
    let other_user = Target::Login {
        host: "web01.example.com".into(),
        user: Some("admin".into()),
    };
    assert!(app.secret_sources_filler_choices(&other_user).is_empty());
    let mail = Target::Login {
        host: "mail.example.org".into(),
        user: None,
    };
    assert!(app.secret_sources_filler_choices(&mail).is_empty());
    assert!(app
        .secret_sources_filler_choices(&Target::Key("/home/ops/.ssh/id_ed25519".into()))
        .is_empty());
    // Bitwarden: only an ssh:// address names an SSH login (a bare host is a web address
    // there).
    let bw = FakeProvider::new(
        "bitwarden",
        &[
            ("r1", "web01 site", "root", "web01.example.com"),
            ("r2", "web01 shell", "root", "ssh://web01.example.com:22"),
        ],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, bw);
    let choices = app.secret_sources_filler_choices(&web);
    assert_eq!(
        choices
            .iter()
            .map(|c| (c.id.as_str(), c.label.as_str()))
            .collect::<Vec<_>>(),
        [
            ("source:kdbx:ops/Servers/web01", "ops: web01"),
            ("source:bw:web01 shell", "Bitwarden: web01 shell")
        ]
    );
    // The value, read when chosen.
    let Resolved::Entry(index, entry) = app.secret_sources.resolve(&name("kdbx:ops/Servers/web01"))
    else {
        panic!("resolved");
    };
    let secret = fill_job(app.secret_sources.list[index].provider().as_ref(), &entry)
        .unwrap()
        .take()
        .unwrap();
    assert_eq!(secret.expose(), b"W3b01-ops-day!");
    // The filler's offer starts with it (the keyring of the tests has nothing).
    let _ = app.secret_sources_fill(1, false, "source:kdbx:ops/Servers/nothing");
    // A locked vault: no offer.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    assert!(app.secret_sources_filler_choices(&web).is_empty());
}

#[test]
fn the_script_level_and_the_access_log_on_the_page() {
    let (mut app, _dir, _) = app_with(&[], true);
    open_page(&mut app);
    assert_eq!(
        page(&app).shown.level,
        crate::modules::secrets::vault::Approval::Confirm
    );
    set_level(&mut app, crate::modules::secrets::vault::Approval::Blocked);
    assert_eq!(
        app.settings.secrets.script_access,
        crate::modules::secrets::vault::Approval::Blocked
    );
    assert_eq!(
        page(&app).shown.level,
        crate::modules::secrets::vault::Approval::Blocked
    );
    // The log as read on a thread, shown without values.
    let record = crate::modules::secrets::access::log::Record {
        time: 1_798_000_000,
        decision: crate::modules::secrets::access::log::Decision::DeniedBlocked,
        level: Some(crate::modules::secrets::vault::Approval::Blocked),
        names: "bw:api".into(),
        pid: 4242,
        exe: "/usr/bin/deploy".into(),
        parent: "/usr/bin/bash".into(),
    };
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Log(vec![record])),
    ));
    let log = &page(&app).shown.log;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].decision, "Blocked");
    assert_eq!(log[0].names, "bw:api");
    assert_eq!(log[0].program, "/usr/bin/deploy (4242)");
    // Unlocked, the level may be loosened.
    set_level(&mut app, crate::modules::secrets::vault::Approval::Confirm);
    assert_eq!(
        app.settings.secrets.script_access,
        crate::modules::secrets::vault::Approval::Confirm
    );
    // Locked, only made stricter (and the page says why not looser).
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    set_level(
        &mut app,
        crate::modules::secrets::vault::Approval::ConfirmTouch,
    );
    assert_eq!(
        app.settings.secrets.script_access,
        crate::modules::secrets::vault::Approval::ConfirmTouch
    );
    assert_eq!(page(&app).level_refused, None);
    for looser in [
        crate::modules::secrets::vault::Approval::Confirm,
        crate::modules::secrets::vault::Approval::Free,
    ] {
        // The page offers no looser level while locked (it says why) and the application
        // refuses it again whatever asks.
        sources_msg(&mut app, PageMsg::LevelRefused);
        set_level(&mut app, looser);
        assert_eq!(
            app.settings.secrets.script_access,
            crate::modules::secrets::vault::Approval::ConfirmTouch,
            "{looser:?}"
        );
        assert!(page(&app).level_refused.is_some());
        assert_eq!(
            page(&app).shown.level,
            crate::modules::secrets::vault::Approval::ConfirmTouch
        );
    }
}

#[test]
fn a_vault_lock_locks_only_what_patina_unlocked() {
    let mut sources = Sources::default();
    let open = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], true);
    let theirs = FakeProvider::new("keyring", &[], false);
    // Unlocked by Patina, but its last look failed (the program did not answer).
    let opened = FakeProvider::new("keyring-opened", &[], true);
    // A KeePass file that was not there at the last look may still hold its key.
    let file = FakeProvider::new("kdbx:1", &[], true);
    for (kind, provider, state, was_opened) in [
        (
            SourceKind::Bitwarden,
            open.clone() as Arc<dyn Provider>,
            ProviderState::Unlocked,
            false,
        ),
        (
            SourceKind::Keyring,
            theirs.clone(),
            ProviderState::Locked,
            false,
        ),
        (
            SourceKind::Keyring,
            opened.clone(),
            ProviderState::Missing,
            true,
        ),
        (
            SourceKind::Kdbx,
            file.clone(),
            ProviderState::Missing,
            false,
        ),
    ] {
        let mut source = Source::new(kind, None, provider);
        source.view.state = Some(state);
        source.opened = was_opened;
        sources.list.push(source);
    }
    assert!(sources.any_open());
    let to_lock = sources.lock_all();
    assert_eq!(
        to_lock.iter().map(|p| p.id()).collect::<Vec<_>>(),
        ["bitwarden", "keyring-opened", "kdbx:1"],
        "what Patina opened and every KeePass file, never what the user opened elsewhere"
    );
    assert_eq!(sources.epoch, 1);
    assert!(!sources.any_open());
    assert!(sources
        .list
        .iter()
        .all(|s| s.view.state.is_none() && !s.opened));
}

/// Attack: the screen locked a moment ago (the regular check, every 5 s, has not seen it) and
/// someone at the keyboard unlocks a password manager, or an unlock ends just then: the vault
/// locks first, nothing stays open.
#[test]
fn a_screen_lock_not_seen_yet_wins_over_a_password_manager_unlock() {
    let (mut app, _dir, _) = app_with(&[], true);
    let screen = crate::modules::secrets::session::signals::fake::FakeSignals::default();
    app.secrets = std::mem::replace(
        &mut app.secrets,
        crate::modules::secrets::session::Secrets::new(None),
    )
    .with_signals(Box::new(screen.clone()));
    let provider = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], false);
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    open_page(&mut app);
    sources_msg(&mut app, PageMsg::OpenUnlock("bitwarden".into()));
    sources_msg(&mut app, PageMsg::Input(Field::Password, typed("master")));
    screen.screen_lock();
    sources_msg(&mut app, PageMsg::Unlock);
    assert!(
        !app.secrets.is_unlocked(),
        "the screen lock locked the vault"
    );
    assert!(!app.secret_sources.list[0].view.busy, "no unlock started");
    assert_eq!(provider.state(), ProviderState::Locked);
    assert!(page(&app).password.is_empty());
    // Unlocked again; an unlock that ends right after a screen lock is undone.
    app.secrets
        .opened(crate::modules::secrets::session::testing::open(
            app.secrets.path().unwrap(),
            crate::modules::secrets::session::testing::PASSWORD,
        ));
    let _ = app.secret_sources_sync();
    let epoch = app.secret_sources.epoch;
    let looked = look(
        provider.as_ref(),
        epoch,
        Some(Unlock::Master(Zeroizing::new(b"master".to_vec()))),
    );
    assert!(looked.opened);
    screen.screen_lock();
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Looked(looked)),
    ));
    assert!(!app.secrets.is_unlocked());
    assert_eq!(app.secret_sources.list[0].view.state, None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.state() != ProviderState::Locked {
        assert!(Instant::now() < deadline, "the session was not ended");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_unlock_that_ends_after_the_vault_lock_is_undone_whatever_it_lists() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], false);
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    // An unlock that succeeds marks the source as Patina's to lock.
    look_now(
        &mut app,
        provider.as_ref(),
        Some(Unlock::Master(Zeroizing::new(b"master".to_vec()))),
    );
    assert!(app.secret_sources.list[0].opened);
    assert!(app.secret_sources.list[0].unlocked());
    // The vault locks with an unlock still running; it ends with a session but a failed look.
    let _ = app.secret_sources_sync();
    assert!(app.secret_sources.vault_open);
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    let deadline = Instant::now() + Duration::from_secs(10);
    while provider.locks.load(Ordering::SeqCst) < 1 {
        assert!(Instant::now() < deadline, "not locked with the vault");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!app.secret_sources.vault_open);
    *provider.unlocked.lock().unwrap() = true;
    let stale = super::app::Looked {
        epoch: 0,
        id: "bitwarden".into(),
        state: ProviderState::Missing,
        listing: None,
        logged_out: false,
        error: None,
        opened: true,
    };
    let _ = app.update(Message::Secrets(
        crate::modules::secrets::app::Msg::Sources(Done::Looked(stale)),
    ));
    while provider.locks.load(Ordering::SeqCst) < 2 {
        assert!(Instant::now() < deadline, "the late session was not ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(app.secret_sources.list[0].view.state, None);
}

#[test]
fn the_command_line_takes_entry_names() {
    use crate::modules::secrets::access::cli::{parse, Cli};
    let args = |list: &[&str]| -> Vec<std::ffi::OsString> { list.iter().map(Into::into).collect() };
    assert_eq!(
        parse(&args(&[
            "secret",
            "get",
            "kdbx:work/Servers/db01 <primary>"
        ])),
        Ok(Cli::Get(name("kdbx:work/Servers/db01 <primary>")))
    );
    let Ok(Cli::Run { env, .. }) = parse(&args(&[
        "run",
        "--env",
        "PGPASSWORD=secret:kdbx:work/Servers/db01",
        "--env",
        "TOKEN=secret:bw:api",
        "--env",
        "LOWER=secret:bw:API",
        "--",
        "psql",
    ])) else {
        panic!("parsed");
    };
    assert_eq!(env[0].1, name("kdbx:work/Servers/db01"));
    assert_eq!(
        env[2].1,
        name("bw:API"),
        "entry names are exact, other cases are others"
    );
    for bad in ["bw: padded", "vault:x", "bw:line\nbreak", "kdbx:"] {
        assert!(parse(&args(&["secret", "get", bad])).is_err(), "{bad:?}");
    }
    // Two vault names that differ only in case stay a usage error.
    assert!(parse(&args(&[
        "run",
        "--env",
        "A=secret:db",
        "--env",
        "B=secret:DB",
        "--",
        "x"
    ]))
    .is_err());
}

#[test]
fn settings_items_of_keepass_files_are_checked() {
    assert_eq!(
        KdbxFile::from_config("/home/ops/a.kdbx"),
        Some(KdbxFile {
            path: "/home/ops/a.kdbx".into(),
            key_file: None
        })
    );
    let both = KdbxFile::from_config("/home/ops/a.kdbx\t/media/k.keyx").unwrap();
    assert_eq!(both.key_file.as_deref(), Some(Path::new("/media/k.keyx")));
    assert_eq!(both.to_config(), "/home/ops/a.kdbx\t/media/k.keyx");
    for bad in [
        "",
        "a.kdbx",
        "/a.kdbx\t",
        "/a.kdbx\tkey",
        "/a\nb.kdbx",
        "/a.kdbx\t/k\t/x",
        &format!("/{}", "x".repeat(5000)),
    ] {
        assert_eq!(KdbxFile::from_config(bad), None, "{bad:?}");
    }
}

#[test]
fn the_texts_are_translated() {
    crate::i18n::tests::assert_translated(include_str!("app.rs"));
    crate::i18n::tests::assert_translated(include_str!("name.rs"));
}

// ---------------------------------------------------------------------------
// A7: attacks on the approval by name, the lock, the filler's addresses
// ---------------------------------------------------------------------------

fn allow_front(app: &mut App) {
    let id = app.secret_access.broker().front().unwrap().id;
    std::thread::sleep(
        crate::modules::secrets::access::broker::ARM_DELAY + Duration::from_millis(50),
    );
    let _ = app.secret_access_message(crate::modules::secrets::access::app::Msg::Allow(id));
}

/// Attack: the card shows `bw:web01`; before "Allow" the entry that had the name is renamed and
/// another one takes the name (the page's list is as old as its last look). The value of the
/// entry that had the name must not answer for it, and nothing else is read either.
#[test]
fn an_entry_renamed_after_the_listing_does_not_answer_for_the_approved_name() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new(
        "bitwarden",
        &[("r1", "web01", "", ""), ("r2", "web02", "", "")],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let rx = ask(&mut app, &["bw:web01"]);
    assert!(rx.try_recv().is_err(), "the card asks");
    {
        let mut renamed = provider.renamed.lock().unwrap();
        renamed.insert("r1".into(), "web01 (old)".into());
        renamed.insert("r2".into(), "web01".into());
    }
    allow_front(&mut app);
    let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(
        matches!(reply.answer, Answer::NotFound(0)),
        "{:?}",
        reply.answer
    );
    assert_eq!(provider.reads.load(Ordering::SeqCst), 0, "nothing was read");
    // The same name given to a second entry (a new twin) is refused as well.
    let provider = FakeProvider::new(
        "bitwarden2",
        &[("r1", "api key", "", ""), ("r2", "other", "", "")],
        true,
    );
    app.secret_sources.list.clear();
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let rx = ask(&mut app, &["bw:api key"]);
    provider
        .renamed
        .lock()
        .unwrap()
        .insert("r2".into(), "api key".into());
    allow_front(&mut app);
    let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(reply.answer, Answer::NotFound(0)));
    assert_eq!(provider.reads.load(Ordering::SeqCst), 0);
    // Unchanged: the value comes.
    let provider = FakeProvider::new("bitwarden3", &[("r1", "api key", "", "")], true);
    app.secret_sources.list.clear();
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let rx = ask(&mut app, &["bw:api key"]);
    allow_front(&mut app);
    assert_eq!(
        values(rx.recv_timeout(Duration::from_secs(10)).unwrap()),
        [b"pw of api key".to_vec()]
    );
}

/// Attack: the vault locks while an approved read is under way. The value must not be
/// delivered behind a locked vault.
#[test]
fn a_value_read_while_the_vault_locks_is_not_delivered() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new("bitwarden", &[("r1", "web01", "", "")], true);
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let locks = app.secrets.lock_count();
    // The lock happens on the thread of the read, after the approval.
    *provider.during_read.lock().unwrap() = Some(Box::new(move || {
        locks.fetch_add(1, Ordering::SeqCst);
    }));
    let rx = ask(&mut app, &["bw:web01"]);
    allow_front(&mut app);
    let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(reply.answer, Answer::Locked), "{:?}", reply.answer);
    assert_eq!(provider.reads.load(Ordering::SeqCst), 1);
    // The counter really is the vault's: a real lock counts.
    let before = app.secrets.lock_count().load(Ordering::SeqCst);
    assert!(app.secrets.lock());
    assert_eq!(app.secrets.lock_count().load(Ordering::SeqCst), before + 1);
    assert!(!app.secrets.lock());
    assert_eq!(app.secrets.lock_count().load(Ordering::SeqCst), before + 1);
}

/// Attack: the screen locked a moment ago (the regular check has not seen it); a script asks for
/// a free secret of the vault. Nothing is answered: the vault locks first.
#[test]
fn a_request_after_a_screen_lock_not_seen_yet_gets_nothing() {
    let (mut app, _dir, _) = app_with(
        &[("free-one", crate::modules::secrets::vault::Approval::Free)],
        true,
    );
    app.settings.secrets.script_access = crate::modules::secrets::vault::Approval::Free;
    let screen = crate::modules::secrets::session::signals::fake::FakeSignals::default();
    app.secrets = std::mem::replace(
        &mut app.secrets,
        crate::modules::secrets::session::Secrets::new(None),
    )
    .with_signals(Box::new(screen.clone()));
    // Without the screen lock the request is served at once.
    let rx = ask(&mut app, &["free-one"]);
    assert!(rx.try_recv().is_ok());
    screen.screen_lock();
    let rx = ask(&mut app, &["free-one"]);
    assert!(
        !app.secrets.is_unlocked(),
        "the screen lock locked the vault"
    );
    match rx.try_recv() {
        Err(_) => {}
        Ok(reply) => assert!(
            !matches!(reply.answer, Answer::Values(_)),
            "a value behind a locked screen"
        ),
    }
}

/// Attack: the filler's value comes from its thread after the vault locked (or after a lock and
/// an unlock): it is dropped, not typed.
#[test]
fn a_filler_value_that_comes_after_a_vault_lock_is_dropped() {
    let (mut app, _dir, _) = app_with(&[], true);
    let secret = || {
        crate::modules::filler::app::checked_secret(crate::modules::filler::password::Secret::new(
            b"hunter2-ops".to_vec(),
        ))
        .unwrap()
    };
    let epoch = app.secret_sources.epoch;
    assert!(app.filled(epoch, Ok(secret())).is_ok(), "still unlocked");
    // A stale epoch (the vault locked and was unlocked again).
    assert!(app.filled(epoch + 1, Ok(secret())).is_err());
    // The vault locked.
    assert!(app.secrets.lock());
    let error = app.filled(epoch, Ok(secret())).unwrap_err();
    assert_eq!(error, "The vault is locked.");
}

/// Attack: addresses that read as one host to a person or a program and as another to the
/// next. Only clean `user@host` (or bare host, KeePass only) and `ssh://`/`sftp://` count.
#[test]
fn look_alike_addresses_are_not_offered_to_the_filler() {
    use super::app::login_url;
    for good in [
        "ssh://web01.example.com",
        "SSH://root@web01.example.com:2222/path",
        "sftp://web01.example.com",
        "ssh://[2001:db8::1]:22",
    ] {
        assert!(login_url(good, false), "{good}");
        assert!(login_url(good, true), "{good}");
    }
    for bare in ["web01.example.com", "root@web01.example.com"] {
        assert!(login_url(bare, true), "{bare}");
        assert!(
            !login_url(bare, false),
            "{bare}: Bitwarden reads it as a web address"
        );
    }
    for bad in [
        "",
        "https://web01.example.com",
        "http://web01.example.com",
        "javascript:alert(1)//ssh://web01.example.com",
        "ftp://web01.example.com",
        "evil.example\\@web01.example.com",
        "ssh://evil.example\\@web01.example.com",
        "ssh://a@b@web01.example.com",
        "ssh://web01.example.com:22@evil.example",
        "ssh://root:secret@web01.example.com",
        "ssh://-oProxyCommand=x@web01.example.com",
        "ssh://@web01.example.com",
    ] {
        assert!(!login_url(bad, true), "{bad:?}");
        assert!(!login_url(bad, false), "{bad:?}");
    }
}

/// Attack: names that try to be two things at once. Duplicates, separators, look-alike
/// characters, hidden characters: every name leads to exactly one entry or to none.
#[test]
fn names_that_could_mean_two_entries_lead_to_none() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new(
        "bitwarden",
        &[
            ("aaaaaaaa-0000-0000-0000-000000000001", "paypal", "", ""),
            // Cyrillic "а": another name, not the same one.
            (
                "aaaaaaaa-0000-0000-0000-000000000002",
                "p\u{430}ypal",
                "",
                "",
            ),
            // A name that is the id of another entry: both names are refused.
            (
                "aaaaaaaa-0000-0000-0000-000000000003",
                "aaaaaaaa-0000-0000-0000-000000000001",
                "",
                "",
            ),
            // Hidden characters, a line break, a run of blanks: no script name at all.
            (
                "aaaaaaaa-0000-0000-0000-000000000004",
                "pay\u{200b}pal",
                "",
                "",
            ),
            ("aaaaaaaa-0000-0000-0000-000000000005", "pay\npal", "", ""),
            ("aaaaaaaa-0000-0000-0000-000000000006", "pay  pal", "", ""),
            (
                "aaaaaaaa-0000-0000-0000-000000000007",
                "a, bw:paypal",
                "",
                "",
            ),
        ],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider);
    let sources = &app.secret_sources;
    let leads = |text: &str| match SecretRef::new(text) {
        Ok(name) => sources.resolve(&name),
        Err(_) => Resolved::Missing,
    };
    let entry = |n: u8| {
        Resolved::Entry(
            0,
            EntryRef::new(format!("aaaaaaaa-0000-0000-0000-00000000000{n}")),
        )
    };
    // Hidden characters and breaks are cleaned from titles for the page and for names, so the
    // twin of "paypal" with a zero-width space is the same name: both are refused.
    assert_eq!(leads("bw:paypal"), Resolved::Missing);
    assert_eq!(leads("bw:pay pal"), Resolved::Missing);
    assert_eq!(leads("bw:p\u{430}ypal"), entry(2));
    assert_eq!(leads("bw:a, bw:paypal"), entry(7));
    // The id of an entry is also the name of another: neither leads anywhere.
    assert_eq!(
        leads("bw:aaaaaaaa-0000-0000-0000-000000000001"),
        Resolved::Missing
    );
    // A script cannot ask for the hidden spellings, or other cases, at all.
    for text in [
        "bw:pay\u{200b}pal",
        "bw:pay\npal",
        "bw:pay  pal",
        "bw:PAYPAL",
        "bw:paypal ",
    ] {
        assert_eq!(leads(text), Resolved::Missing, "{text:?}");
    }
    let scripts: Vec<bool> = sources.list[0]
        .view
        .entries
        .iter()
        .map(|listed| listed.script.is_some())
        .collect();
    assert_eq!(scripts, [false, true, false, false, false, false, true]);
}

/// Attack: KeePass groups and titles that spell the same path. Both entries lose the name.
#[test]
fn keepass_paths_that_spell_the_same_name_lead_to_none() {
    use super::name::entry_name;
    let one = entry_name(SourceKind::Kdbx, "work", "A / B", "C");
    let two = entry_name(SourceKind::Kdbx, "work", "A", "B/C");
    assert_eq!(one, two, "the same spelling");
    let (mut view, entry) = (
        View::default(),
        |reference: &str, group: &str, title: &str| {
            ProviderEntry::shown(EntryRef::new(reference), title, "", "", group)
        },
    );
    view.listed(
        SourceKind::Kdbx,
        "work",
        Listing {
            entries: vec![entry("1", "A / B", "C"), entry("2", "A", "B/C")],
            locked: Vec::new(),
        },
    );
    assert!(view.entries.iter().all(|listed| listed.script.is_none()));
    assert_eq!(view.names.get("kdbx:work/A/B/C"), Some(&None));
}

/// Attack: a log line forged through names (a tab, a line break, a line that looks like
/// another record) and a request with the longest names: one line, all names kept.
#[test]
fn the_access_log_cannot_be_forged_and_keeps_every_name() {
    use crate::modules::secrets::access::log::{Decision, Record};
    let forged = Record {
        time: 1_798_592_523,
        decision: Decision::Allowed,
        level: Some(crate::modules::secrets::vault::Approval::Confirm),
        names: "x\n2026-12-30T01:02:03Z\tallowed\tfree\tdb\t1\t/bin/sh\t/bin/sh\r\u{202e}y".into(),
        pid: 4242,
        exe: "/bin/a\tb\nc".into(),
        parent: "?".into(),
    };
    let line = forged.line();
    assert_eq!(line.matches('\n').count(), 1, "{line:?}");
    assert_eq!(line.matches('\t').count(), 6, "{line:?}");
    assert!(!line.contains('\r') && !line.contains('\u{202e}'));
    assert!(Record::parse(&line).is_some());
    // Sixteen names of the longest size: the last one is still in the line.
    let names: Vec<String> = (0..16)
        .map(|i| {
            format!(
                "bw:{i:02}{}",
                "x".repeat(crate::modules::secrets::sources::MAX_REF - 5)
            )
        })
        .collect();
    let record = Record {
        names: names.join(","),
        ..forged
    };
    let line = record.line();
    assert!(line.contains(&names[15]), "the last name was cut off");
    assert_eq!(Record::parse(&line).unwrap().names, names.join(","));
}

/// The words of the log on the page are cut for the page (the file keeps them all).
#[test]
fn a_long_log_line_is_cut_on_the_page_only() {
    use crate::modules::secrets::access::log::{Decision, Record};
    let (mut app, _dir, _) = app_with(&[], true);
    open_page(&mut app);
    app.secret_sources.log = vec![Record {
        time: 1_798_592_523,
        decision: Decision::Allowed,
        level: None,
        names: "n".repeat(4000),
        pid: 1,
        exe: "/bin/a".into(),
        parent: "?".into(),
    }];
    app.secret_sources_page_refresh();
    let shown = &page(&app).shown.log[0].names;
    assert!(
        shown.chars().count() <= 601 && shown.ends_with('…'),
        "{}",
        shown.len()
    );
}

/// Attack: the filler offers "Bitwarden: web01 shell"; the entry is renamed before it is
/// chosen. Nothing is typed from the entry that no longer has the name.
#[test]
fn the_filler_does_not_type_an_entry_renamed_since_the_offer() {
    let (mut app, _dir, _) = app_with(&[], true);
    let provider = FakeProvider::new(
        "bitwarden",
        &[
            ("r1", "web01 shell", "root", "ssh://web01.example.com"),
            ("r2", "other", "root", "ssh://other.example.com"),
        ],
        true,
    );
    add_source(&mut app, SourceKind::Bitwarden, None, provider.clone());
    let target = name("bw:web01 shell");
    let Resolved::Entry(index, entry) = app.secret_sources.resolve(&target) else {
        panic!("resolved");
    };
    let provider_dyn = app.secret_sources.list[index].provider();
    let place = (SourceKind::Bitwarden, "");
    let secret = super::app::fill_named(provider_dyn.as_ref(), place, &target, &entry)
        .unwrap()
        .take()
        .unwrap();
    assert_eq!(secret.expose(), b"pw of web01 shell");
    let reads = provider.reads.load(Ordering::SeqCst);
    provider
        .renamed
        .lock()
        .unwrap()
        .insert("r1".into(), "web01 shell (old)".into());
    let refused = super::app::fill_named(provider_dyn.as_ref(), place, &target, &entry);
    assert!(refused.is_err());
    assert_eq!(provider.reads.load(Ordering::SeqCst), reads, "not read");
}

// ---------------------------------------------------------------------------
// Presentation mode and the values of every password manager
// ---------------------------------------------------------------------------

/// What every view, copy, export and log does with a value the managers gave: the system
/// keyring, a KeePass file and Bitwarden are walked one by one, each read through the broker the
/// way a script reads it. Before the first read nothing is known; after it the value is masked
/// wherever a value can stand; after the vault lock it is forgotten again.
#[test]
fn values_of_every_password_manager_are_masked_wherever_a_value_can_show() {
    use crate::modules::case::evidence::redact::{Options, Redactor};
    let (mut app, _dir, _) = app_with(&[], true);
    app.settings.secrets.script_access = crate::modules::secrets::vault::Approval::Confirm;
    let mut read = Vec::new();
    for kind in SourceKind::ALL {
        let entry = format!("{}-entry", kind.prefix());
        let user = format!("user-{}", kind.prefix());
        let url = format!("ssh://host-{}.corp.example", kind.prefix());
        let id = format!("fake-{}", kind.prefix());
        let provider = FakeProvider::new(&id, &[("r1", &entry, &user, &url)], true);
        let file = (kind == SourceKind::Kdbx).then(|| KdbxFile {
            path: "/home/ops/vaults/ops.kdbx".into(),
            key_file: None,
        });
        if file.is_some() {
            // A KeePass file the settings do not name is dropped with the next message.
            app.settings.secrets.kdbx_files = vec!["/home/ops/vaults/ops.kdbx".into()];
        }
        add_source(&mut app, kind, file, provider);
        let source = app
            .secret_sources
            .list
            .iter()
            .find(|source| source.kind == kind)
            .unwrap();
        let script = source
            .view
            .entries
            .first()
            .unwrap_or_else(|| panic!("no entry for {kind:?}: {:?}", source.view))
            .script
            .clone()
            .unwrap_or_else(|| panic!("a script name for {kind:?}: {:?}", source.view));
        let value = format!("pw of {entry}");
        // Nothing has been read: nothing to look for.
        assert!(
            crate::modules::secrets::vault::mask::finds(&value).is_empty(),
            "{kind:?}"
        );
        let rx = ask(&mut app, &[&script]);
        allow_front(&mut app);
        let reply = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(values(reply), [value.clone().into_bytes()], "{kind:?}");
        read.push(value);
    }
    // The next message of the app takes the masking up (every message does).
    let _ = app.update(Message::SecretsTick);
    // Only host and user names (Patina knows these from the listings), no patterns.
    use crate::modules::case::evidence::redact::Category;
    app.settings.presentation.mask = vec![Category::Host, Category::User];
    let _ = app.present_toggle();
    app.present_view_begin();
    // The users and the hosts of the URLs of the listed entries are known names too.
    for kind in SourceKind::ALL {
        let line = format!("user-{0}@host-{0}.corp.example", kind.prefix());
        let shown = app.present_text(line);
        assert!(
            !shown.contains("user-") && !shown.contains("host-"),
            "{shown}"
        );
    }
    for value in &read {
        let line = format!("export TOKEN={value} # end");
        // The screen's text, the interface's texts (cards, lists, the IOC card, toasts).
        let shown = app.present_text(line.clone());
        assert!(!shown.contains(value.as_str()), "screen: {shown}");
        assert!(
            shown.ends_with("# end") && shown.contains("TOKEN="),
            "{shown}"
        );
        assert!(!crate::present_view::shown(value.as_str()).contains(value.as_str()));
        // A copy.
        let _ = app.copy_to_clipboard(line.clone());
        let copied = app.present.copies.borrow().last().cloned().unwrap();
        assert!(!copied.contains(value.as_str()), "copy: {copied}");
        // The evidence log, an export and what goes to the assistant.
        let mut redactor = Redactor::new(Options::default());
        assert!(!redactor.line(&line).contains(value.as_str()));
        let mut text = line.clone();
        assert_eq!(
            crate::modules::secrets::vault::mask::redact_in_place(&mut text),
            1
        );
        assert_eq!(text, "export TOKEN=[SECRET] # end");
        // The clipboard history keeps no copy that holds one.
        assert!(crate::modules::clipboard::history::has_secret(&line));
    }
    // The vault locks: the sources lock with it and the values are forgotten.
    assert!(app.secrets.lock());
    let _ = app.update(Message::SecretsTick);
    for value in &read {
        assert!(
            crate::modules::secrets::vault::mask::finds(value).is_empty(),
            "{value}"
        );
        assert!(!crate::modules::clipboard::history::has_secret(value));
    }
}

/// The pattern of the clipboard check in `present_app.rs`, for values: a password manager's
/// value is read in three places only (a script's request, the filler's thread, the keyring's
/// filler), and each of them ends in the masking (`secrets::mask::learn`). A new read that does
/// not go through them would leave a value that no view, copy or log masks.
#[test]
fn a_manager_value_is_read_only_where_the_masking_learns_it() {
    fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push((
                    path.display().to_string(),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = Vec::new();
    sources(&root, &mut all);
    // What a read looks like, and the files allowed to make it (with how many).
    let reads: [(&str, &[(&str, usize)]); 2] = [
        (
            "provider.value(",
            &[
                ("modules/secrets/sources/mod.rs", 1),
                ("modules/secrets/sources/app.rs", 1),
            ],
        ),
        (".secret(id)", &[("modules/filler/app.rs", 1)]),
    ];
    for (call, allowed) in reads {
        for (path, source) in &all {
            let path = path.strip_prefix(&format!("{}/", root.display())).unwrap();
            // The providers themselves and the tests.
            if path.starts_with("modules/secrets/providers/") || path.ends_with("tests.rs") {
                continue;
            }
            let count = source.matches(call).count();
            let limit = allowed
                .iter()
                .find(|(file, _)| *file == path)
                .map_or(0, |(_, count)| *count);
            assert!(count <= limit, "{path}: {count} reads with {call}");
        }
    }
    let text = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
    assert!(text("modules/secrets/sources/mod.rs").contains("mask.learn("));
    assert!(text("modules/filler/app.rs").contains("mask::learn("));
    // The filler's value of a KeePass file or Bitwarden comes to `password_fetched` too.
    assert!(text("modules/secrets/sources/app.rs").contains("password_fetched("));
}
