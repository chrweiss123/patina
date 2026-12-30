// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of documentation from command blocks, with the fake AI server on 127.0.0.1 (which also
//! plays the BookStack wiki); never the real network.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

use super::*;
use crate::modal::Modal;
use crate::modules::ai::docs::Kind;
use crate::modules::ai::fake_server::Server;
use crate::modules::ai::log::RequestLog;
use crate::modules::ai::provider::{Config, Kind as ApiKind, Provider};
use crate::plugin::secret::{MemoryStore, SecretText};
use crate::test_dir::TempDir;

const SECRET: &str = "s3cret-token-4711";

/// Runs the work the card started, as its threads would, until none is left.
fn run_jobs(app: &mut App) {
    for _ in 0..20 {
        let jobs = std::mem::take(&mut app.ai.jobs);
        if jobs.is_empty() {
            return;
        }
        for job in jobs {
            let mut messages = Vec::new();
            job(&mut |message| messages.push(message));
            for message in messages {
                let _ = app.update(message);
            }
        }
    }
    panic!("the work never ends");
}

fn ui(app: &mut App, message: Msg) {
    let _ = app.update(Message::Docs(message));
}

fn card(app: &App) -> &State {
    app.w.docs.as_deref().expect("the card is open")
}

/// An app with a config folder in `dir`, the assistant on with the fake server approved, the
/// request log in `dir` and a keyring in memory.
fn app_with(server: &Server, dir: &Path) -> (App, Arc<MemoryStore>) {
    let mut app = crate::test_env::app_with_config(dir);
    let url = server.url();
    app.ai.config = Config {
        enabled: true,
        providers: vec![Provider {
            id: "p1".into(),
            name: "Here".into(),
            kind: ApiKind::Ollama,
            url: url.clone(),
            model: "llama3:8b".into(),
            approved: Some(url),
        }],
    };
    app.ai.log = Arc::new(Mutex::new(RequestLog::open(Some(&dir.join("state")))));
    let store = Arc::new(MemoryStore::default());
    app.ai.set_store(store.clone());
    (app, store)
}

/// A finished command block `command` with `output` in the focused pane.
fn finished_block(app: &App, command: &str, output: &str, exit: i32) -> BlockRef {
    let session = &app.focused().session;
    crate::blocks::tests::feed_session(
        session,
        &crate::blocks::tests::command_output(command, output, exit),
    );
    crate::blocks::tests::feed_session(session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    BlockRef {
        pane: app.focused().id,
        block: session.take_finished()[0].block.id,
    }
}

fn runbooks_folder(dir: &Path) -> PathBuf {
    dir.join("patina").join("runbooks")
}

/// Every file under `dir` that holds `needle`.
fn files_with(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if std::fs::read(&path)
                .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(needle))
            {
                found.push(path);
            }
        }
    }
    found
}

const RUNBOOK: &str = "```markdown\n# Restart nginx\n\nCheck the disk:\n\n```sh\ndf -h\n```\n```\n";

#[test]
fn only_the_ticked_blocks_are_sent_through_the_gate() {
    let server = Server::start();
    server.set_reply("# Restart nginx\n\nCheck:\n\n```sh\ndf -h\n```\n");
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    let first = finished_block(&app, "df -h", "/dev/sda1 100%\r\n", 0);
    let _secret = finished_block(&app, "cat notes", "password-in-output-4711\r\n", 0);
    let third = finished_block(&app, "systemctl restart nginx", "Job failed\r\n", 1);
    // Offered in the block menu (the assistant is set up) and the palette.
    let _ = app.update(Message::View(
        third.pane,
        crate::view::ViewEvent::ContextMenu {
            position: iced::Point::new(10.0, 20.0),
            block: Some(third.block),
        },
    ));
    let menu = app.w.menu.take().expect("the menu opens");
    assert!(crate::menu::choices(&menu, &app.keymap)
        .into_iter()
        .flatten()
        .any(|message| message == crate::menu::Message::Block(crate::menu::BlockOp::Docs, third)));
    assert!(crate::palette_entries::build(&app.palette_snapshot())
        .iter()
        .any(|entry| entry.id == "cmd:ai.docs"));
    // The block menu opens the card with its block ticked.
    let _ = app.update(Message::Menu(crate::menu::Message::Block(
        crate::menu::BlockOp::Docs,
        third,
    )));
    assert!(app.is_open(Modal::Docs));
    // The pane the card works on shows the AI mode indicator.
    assert!(app.ai_active(third.pane).is_some());
    let state = card(&app);
    assert_eq!(state.entries.len(), 3);
    let chosen: Vec<bool> = state.entries.iter().map(|entry| entry.chosen).collect();
    assert_eq!(chosen, [false, false, true]);
    assert_eq!(state.entries[2].exit, Some(1));
    assert_eq!(state.entries[0].block, first.block);
    // The preview is exactly what is sent.
    ui(&mut app, Msg::Toggle(0));
    ui(&mut app, Msg::ShowSent(true));
    ui(&mut app, Msg::Title("Restart nginx".into()));
    let _ = app.view();
    let preview = card(&app).sent_text();
    assert!(preview.contains("$ df -h") && preview.contains("$ systemctl restart nginx"));
    assert!(!preview.contains("password-in-output-4711"));
    assert_eq!(server.connections(), 0, "nothing sent before the click");
    ui(&mut app, Msg::Generate);
    assert!(matches!(card(&app).stage, Stage::Waiting(_)));
    let _ = app.view();
    run_jobs(&mut app);
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    let body: serde_json::Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(body["messages"][0]["role"], "system");
    assert!(body["messages"][0]["content"]
        .as_str()
        .unwrap()
        .contains("runbook"));
    assert_eq!(body["messages"][1]["content"], preview.as_str());
    assert!(!seen[0].body.contains("password-in-output-4711"));
    // The request log has a line for the purpose "docs", without content.
    let entries: Vec<_> = app.ai.log.lock().unwrap().entries().cloned().collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (entries[0].purpose.as_str(), entries[0].outcome.as_str()),
        ("docs", "ok")
    );
    let state = card(&app);
    assert_eq!(state.stage, Stage::Result);
    assert!(state.problems.is_empty(), "{:?}", state.problems);
    assert_eq!(state.name, "Restart nginx");
    let _ = app.view();
}

#[test]
fn the_blocks_keep_the_level_their_pane_had_when_the_card_opened() {
    use crate::modules::ai::levels::Kind as Of;
    let server = Server::start();
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    app.ai.levels.on = true;
    app.ai
        .levels
        .set(Of::Host, "db1.example.com", Some("secret"));
    app.ai
        .levels
        .set(Of::Host, "web1.example.com", Some("public"));
    app.focused_mut().host = Some("db1.example.com".into());
    let block = finished_block(&app, "cat rows", "secret-db-rows-77\r\n", 0);
    let _ = app.update(Message::Menu(crate::menu::Message::Block(
        crate::menu::BlockOp::Docs,
        block,
    )));
    // The pane goes on to a public host while the card is open.
    app.focused_mut().host = Some("web1.example.com".into());
    ui(&mut app, Msg::Generate);
    assert!(app.ai.jobs.is_empty(), "nothing is sent");
    assert_eq!(server.connections(), 0);
    let note = card(&app).note.clone().expect("the card says why");
    assert!(format!("{note:?}").contains("secret"), "{note:?}");
}

#[test]
fn nothing_is_sent_while_the_assistant_is_off() {
    let server = Server::start();
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "uptime", "up 3 days\r\n", 0);
    app.ai.config.enabled = false;
    let _ = app.run_user_command("ai.docs");
    assert!(app.is_open(Modal::Docs));
    assert!(card(&app).entries[0].chosen, "the newest block is ticked");
    let _ = app.view();
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    assert_eq!(server.connections(), 0);
    assert_eq!(card(&app).stage, Stage::Choose);
    assert!(card(&app).note.as_ref().is_some_and(|note| note.error));
}

#[test]
fn a_runbook_is_saved_only_when_it_parses_and_never_over_a_file_without_asking() {
    let server = Server::start();
    // Wrapped in a fence, as models like to answer: the wrapper comes off.
    server.set_reply(RUNBOOK);
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "df -h", "ok\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    let state = card(&app);
    assert_eq!(state.stage, Stage::Result);
    assert!(state.text().starts_with("# Restart nginx"));
    assert!(state.problems.is_empty());
    ui(&mut app, Msg::SaveRunbook);
    let path = runbooks_folder(dir.path()).join("Restart nginx.md");
    let saved = std::fs::read_to_string(&path).expect("saved");
    assert!(crate::runbook::parse(&saved).problems.is_empty());
    assert_eq!(crate::runbook::parse(&saved).steps.len(), 1);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Again: the card asks, the file stays as it is until the answer.
    std::fs::write(&path, "mine").unwrap();
    ui(&mut app, Msg::SaveRunbook);
    assert_eq!(card(&app).ask, Some(Ask::Overwrite(path.clone())));
    let _ = app.view();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    // Escape takes the question back, not the card.
    let _ = app.modal_key(
        Modal::Docs,
        &Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
        true,
    );
    assert!(app.is_open(Modal::Docs) && card(&app).ask.is_none());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    ui(&mut app, Msg::SaveRunbook);
    ui(&mut app, Msg::Confirm);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
    // An edit that breaks a step: the problems show, nothing is saved as a runbook.
    let broken = "# Restart nginx\n\n```sh\ndf -h\n";
    app.w.docs.as_deref_mut().unwrap().set_result(broken);
    ui(&mut app, Msg::Name("broken".into()));
    let _ = app.view();
    assert!(!card(&app).problems.is_empty());
    ui(&mut app, Msg::SaveRunbook);
    assert!(!runbooks_folder(dir.path()).join("broken.md").exists());
    assert!(card(&app).note.as_ref().is_some_and(|note| note.error));
}

#[test]
fn a_markdown_file_is_new_or_written_over_only_after_asking() {
    let server = Server::start();
    server.set_reply("# Article\n\nText.\n");
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "ls", "a\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Kind(Kind::Wiki));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    let body = &server.seen()[0].body;
    assert!(body.contains("wiki article"));
    let path = dir.join("article.md");
    ui(&mut app, Msg::Path("relative.md".into()));
    ui(&mut app, Msg::SaveFile);
    assert!(card(&app).note.as_ref().is_some_and(|note| note.error));
    ui(&mut app, Msg::Path(path.display().to_string()));
    ui(&mut app, Msg::SaveFile);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# Article\n\nText.\n"
    );
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::write(&path, "mine").unwrap();
    ui(&mut app, Msg::SaveFile);
    assert_eq!(card(&app).ask, Some(Ask::Overwrite(path.clone())));
    ui(&mut app, Msg::Dismiss);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
    // A link is never written through.
    let elsewhere = dir.join("elsewhere.md");
    std::fs::write(&elsewhere, "keep").unwrap();
    let link = dir.join("link.md");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    ui(&mut app, Msg::Path(link.display().to_string()));
    ui(&mut app, Msg::SaveFile);
    ui(&mut app, Msg::Confirm);
    assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
    // Copy goes through the masking helper (a task for the clipboard).
    let task = app.update(Message::Docs(Msg::Copy));
    assert!(task.units() > 0);
}

/// The wiki setup with `url`, and the token if `token`; approved, its keyring work not run.
fn set_up_wiki_queued(app: &mut App, url: &str, token: bool) {
    ui(app, Msg::Setup(true));
    ui(app, Msg::SetupUrl(url.into()));
    ui(app, Msg::SetupBook("5".into()));
    if token {
        ui(app, Msg::SetupTokenId("tid".into()));
        ui(app, Msg::SetupSecret(SecretText::new(SECRET.into())));
    }
    ui(app, Msg::SetupSave);
    ui(app, Msg::Confirm);
}

#[test]
fn a_token_saved_right_after_a_removal_is_kept() {
    let server = Server::start();
    let dir = TempDir::new();
    let (mut app, store) = app_with(&server, dir.path());
    ui(&mut app, Msg::Open(None));
    set_up_wiki(&mut app, "https://wiki.example.org", true);
    // A new address drops the old token, and right after, a token for it is saved.
    set_up_wiki_queued(&mut app, "https://wiki2.example.org", false);
    set_up_wiki_queued(&mut app, "https://wiki2.example.org", true);
    let mut jobs = std::mem::take(&mut app.ai.jobs);
    assert_eq!(jobs.len(), 2, "removal, then saving");
    let save = jobs.pop().unwrap();
    let remove = jobs.pop().unwrap();
    // The threads start the other way round: the save still waits for the removal.
    let saving = std::thread::spawn(move || {
        let mut messages = Vec::new();
        save(&mut |message| messages.push(message));
        messages
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    let mut messages = Vec::new();
    remove(&mut |message| messages.push(message));
    messages.extend(saving.join().unwrap());
    for message in messages {
        let _ = app.update(message);
    }
    assert!(
        matches!(
            upload::token(store.as_ref(), "https://wiki2.example.org"),
            Ok(Some(_))
        ),
        "the token is saved"
    );
}

/// The wiki setup with `url`, and the token if `token`; approved.
fn set_up_wiki(app: &mut App, url: &str, token: bool) {
    ui(app, Msg::Setup(true));
    ui(app, Msg::SetupUrl(url.into()));
    ui(app, Msg::SetupBook("5".into()));
    if token {
        ui(app, Msg::SetupTokenId("tid".into()));
        ui(app, Msg::SetupSecret(SecretText::new(SECRET.into())));
    }
    ui(app, Msg::SetupSave);
    ui(app, Msg::Confirm);
    run_jobs(app);
}

#[test]
fn the_wiki_token_only_goes_to_the_address_it_was_saved_for() {
    use crate::plugin::secret::{SecretStore, Token};
    let server = Server::start();
    server.set_reply("# Notes\n\nText.\n");
    let wiki = Server::start();
    let dir = TempDir::new();
    let (mut app, store) = app_with(&server, dir.path());
    finished_block(&app, "uptime", "up\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    set_up_wiki(&mut app, "https://wiki.example.org", true);
    assert_eq!(store.kept(upload::SLOT).len(), 1);
    // Another address: the token is dropped.
    set_up_wiki(&mut app, &wiki.url(), false);
    assert!(store.kept(upload::SLOT).is_empty(), "the token is dropped");
    // A token left over (its removal failed, or an older Patina saved it without an address)
    // is never sent: the upload asks for it again.
    let old = Token::new(&format!("tid:{SECRET}")).unwrap();
    store
        .set(upload::SLOT, upload::KEY_ATTR, "old", &old)
        .unwrap();
    ui(&mut app, Msg::Upload);
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    assert_eq!(wiki.connections(), 0, "nothing is sent");
    let note = card(&app).note.clone().expect("a note");
    assert!(note.error && note.text.contains("again"), "{}", note.text);
}

#[test]
fn an_upload_needs_an_approved_wiki_and_a_yes_and_the_token_stays_in_the_keyring() {
    let server = Server::start();
    server.set_reply("# Restart nginx\n\nText.\n");
    let dir = TempDir::new();
    let (mut app, store) = app_with(&server, dir.path());
    finished_block(&app, "uptime", "up\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    assert_eq!(server.seen().len(), 1);
    // No wiki: no upload button, the setup instead.
    assert!(card(&app).target.is_none());
    ui(&mut app, Msg::Upload);
    assert!(card(&app).ask.is_none());
    ui(&mut app, Msg::Setup(true));
    ui(&mut app, Msg::SetupUrl("http://wiki.example.org".into()));
    ui(&mut app, Msg::SetupBook("5".into()));
    ui(&mut app, Msg::SetupTokenId("tid".into()));
    ui(&mut app, Msg::SetupSecret(SecretText::new(SECRET.into())));
    let _ = app.view();
    // Plain HTTP to another computer is refused.
    ui(&mut app, Msg::SetupSave);
    assert!(card(&app).ask.is_none());
    ui(&mut app, Msg::SetupUrl(server.url()));
    ui(&mut app, Msg::SetupSave);
    assert_eq!(card(&app).ask, Some(Ask::Approve(server.url())));
    let wiki = dir.join("patina").join("wiki.toml");
    assert!(!wiki.exists(), "nothing saved before the approval");
    let _ = app.view();
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    let text = std::fs::read_to_string(&wiki).expect("saved");
    assert!(text.contains(&format!("approved = \"{}\"", server.url())));
    assert_eq!(
        std::fs::metadata(&wiki).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(store.kept(upload::SLOT).len(), 1);
    assert_eq!(
        upload::token(store.as_ref(), &server.url())
            .unwrap()
            .unwrap()
            .expose(),
        format!("tid:{SECRET}")
    );
    // The upload asks first, with the target and the title.
    ui(&mut app, Msg::Upload);
    assert_eq!(
        card(&app).ask,
        Some(Ask::Upload {
            base: server.url(),
            title: "Restart nginx".into()
        })
    );
    let _ = app.view();
    ui(&mut app, Msg::Dismiss);
    run_jobs(&mut app);
    assert_eq!(server.seen().len(), 1, "no upload without the yes");
    ui(&mut app, Msg::Upload);
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    let page = &seen[1];
    assert_eq!(
        (page.method.as_str(), page.path.as_str()),
        ("POST", "/api/pages")
    );
    let expected = format!("Token tid:{SECRET}");
    assert_eq!(page.header("authorization"), Some(expected.as_str()));
    let body: serde_json::Value = serde_json::from_str(&page.body).unwrap();
    assert_eq!(body["book_id"], 5);
    assert_eq!(body["name"], "Restart nginx");
    assert_eq!(body["markdown"], "# Restart nginx\n\nText.\n");
    let note = card(&app).note.clone().expect("a note");
    assert!(!note.error, "{}", note.text);
    assert!(note
        .text
        .contains(&format!("{}/books/ops/page/restart-nginx", server.url())));
    // The token is in no file of the config folder and no log.
    assert!(files_with(dir.path(), SECRET).is_empty());
    // Removing the wiki removes the file and the token.
    ui(&mut app, Msg::SetupRemove);
    run_jobs(&mut app);
    assert!(!wiki.exists());
    assert!(store.kept(upload::SLOT).is_empty());
    ui(&mut app, Msg::Close);
    assert!(!app.is_open(Modal::Docs));
}

#[test]
fn a_request_can_be_cancelled_and_closing_the_card_drops_its_answer() {
    let server = Server::start();
    server.set_reply("# Partial answer that is long enough to come in pieces\n");
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "ls", "a\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    ui(&mut app, Msg::Cancel);
    assert_eq!(card(&app).stage, Stage::Choose);
    // The answer of the cancelled request is dropped.
    run_jobs(&mut app);
    assert_eq!(card(&app).stage, Stage::Choose);
    ui(&mut app, Msg::Generate);
    ui(&mut app, Msg::Close);
    run_jobs(&mut app);
    assert!(app.w.docs.is_none());
}

#[test]
fn an_xhtml_file_gets_the_storage_format_of_confluence() {
    let server = Server::start();
    server.set_reply("# Article\n\n<b>Text</b> & `code`\n");
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "ls", "a\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Kind(Kind::Wiki));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    let path = dir.join("article.xhtml");
    ui(&mut app, Msg::Path(path.display().to_string()));
    ui(&mut app, Msg::SaveFile);
    let expected = "<h1>Article</h1>\n<p>&lt;b&gt;Text&lt;/b&gt; &amp; <code>code</code></p>\n";
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Written over after asking, again as storage format.
    std::fs::write(&path, "mine").unwrap();
    ui(&mut app, Msg::SaveFile);
    assert_eq!(card(&app).ask, Some(Ask::Overwrite(path.clone())));
    ui(&mut app, Msg::Confirm);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert_eq!(server.seen().len(), 1, "saving uses no network");
}

fn cf(app: &mut App, message: Cf) {
    ui(app, Msg::Confluence(message));
}

/// The Confluence setup with `url`, space `OPS` under page 12, and the credential if `email`
/// or `token` is not empty; approved.
fn set_up_confluence(app: &mut App, url: &str, email: &str, token: &str) {
    cf(app, Cf::Setup(true));
    cf(app, Cf::Url(url.into()));
    cf(app, Cf::Space("OPS".into()));
    cf(app, Cf::Parent("12".into()));
    cf(app, Cf::Email(email.into()));
    cf(app, Cf::Token(SecretText::new(token.into())));
    cf(app, Cf::Save);
    assert_eq!(
        card(app).ask,
        Some(Ask::ConfluenceApprove(url.trim_end_matches('/').into()))
    );
    let _ = app.view();
    ui(app, Msg::Confirm);
    run_jobs(app);
}

use crate::modules::ai::confluence_upload as cu;
use crate::modules::ai::docs_confluence::Cf;

#[test]
fn a_confluence_upload_needs_an_approved_site_and_a_yes_and_sends_storage_format() {
    let server = Server::start();
    server.set_reply("# Restart nginx\n\n```sh\nsudo systemctl restart nginx\n```\n");
    let dir = TempDir::new();
    let (mut app, store) = app_with(&server, dir.path());
    finished_block(&app, "uptime", "up\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    // Not set up: no question.
    cf(&mut app, Cf::Upload);
    assert!(card(&app).ask.is_none());
    // Plain HTTP to another computer, a bad space and a bad e-mail are refused; nothing saved.
    cf(&mut app, Cf::Setup(true));
    let _ = app.view();
    cf(&mut app, Cf::Url("http://confluence.example.org".into()));
    cf(&mut app, Cf::Space("OPS".into()));
    cf(&mut app, Cf::Save);
    assert!(card(&app).ask.is_none());
    cf(&mut app, Cf::Url(server.url()));
    cf(&mut app, Cf::Space("".into()));
    cf(&mut app, Cf::Save);
    assert!(card(&app).ask.is_none());
    cf(&mut app, Cf::Space("OPS".into()));
    cf(&mut app, Cf::Email("not-an-address".into()));
    cf(&mut app, Cf::Token(SecretText::new(SECRET.into())));
    cf(&mut app, Cf::Save);
    assert!(card(&app).ask.is_none());
    let file = dir.join("patina").join(cu::FILE_NAME);
    assert!(!file.exists(), "nothing saved before the approval");
    // Escape takes the setup back.
    let _ = app.docs_key(&Key::Named(Named::Escape), Modifiers::empty(), false);
    assert!(card(&app).confluence_setup.is_none());
    // Cloud: e-mail and API token, sent as Basic.
    set_up_confluence(
        &mut app,
        &format!("{}/", server.url()),
        "ops@example.org",
        SECRET,
    );
    let text = std::fs::read_to_string(&file).expect("saved");
    assert!(text.contains(&format!("approved = \"{}\"", server.url())));
    assert!(text.contains("space = \"OPS\"") && text.contains("parent = 12"));
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(store.kept(cu::SLOT).len(), 1);
    assert!(
        store.kept(upload::SLOT).is_empty(),
        "BookStack's slot untouched"
    );
    // The upload asks first, with the site, the space and the title.
    cf(&mut app, Cf::Upload);
    assert_eq!(
        card(&app).ask,
        Some(Ask::ConfluenceUpload {
            base: server.url(),
            space: "OPS".into(),
            title: "Restart nginx".into()
        })
    );
    let _ = app.view();
    ui(&mut app, Msg::Dismiss);
    run_jobs(&mut app);
    assert_eq!(server.seen().len(), 1, "no upload without the yes");
    cf(&mut app, Cf::Upload);
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    let seen = server.seen();
    assert_eq!(seen.len(), 2);
    let page = &seen[1];
    assert_eq!(
        (page.method.as_str(), page.path.as_str()),
        ("POST", "/rest/api/content")
    );
    let basic = format!(
        "Basic {}",
        crate::plugin::file::encode_base64(format!("ops@example.org:{SECRET}").as_bytes())
    );
    assert_eq!(page.header("authorization"), Some(basic.as_str()));
    let body: serde_json::Value = serde_json::from_str(&page.body).unwrap();
    assert_eq!(body["title"], "Restart nginx");
    assert_eq!(body["space"]["key"], "OPS");
    assert_eq!(body["ancestors"][0]["id"], 12);
    let storage = body["body"]["storage"]["value"].as_str().unwrap();
    assert!(storage.starts_with("<h1>Restart nginx</h1>"), "{storage}");
    assert!(storage.contains("<ac:parameter ac:name=\"language\">bash</ac:parameter>"));
    let note = card(&app).note.clone().expect("a note");
    assert!(!note.error, "{}", note.text);
    // The page's address on the approved site, not the one the answer names.
    assert!(
        note.text.contains(&format!(
            "{}/spaces/OPS/pages/98765/Restart+nginx",
            server.url()
        )),
        "{}",
        note.text
    );
    assert!(!note.text.contains("elsewhere"));
    // Data Center: a personal access token as Bearer replaces it.
    set_up_confluence(&mut app, &server.url(), "", "pat-4711");
    cf(&mut app, Cf::Upload);
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    assert_eq!(
        server.seen()[2].header("authorization"),
        Some("Bearer pat-4711")
    );
    // The credential is in no file of the config folder and no log.
    assert!(files_with(dir.path(), SECRET).is_empty());
    assert!(files_with(dir.path(), "pat-4711").is_empty());
    // Removing the upload removes the file and the credential.
    cf(&mut app, Cf::Remove);
    run_jobs(&mut app);
    assert!(!file.exists());
    assert!(store.kept(cu::SLOT).is_empty());
    assert!(card(&app).confluence.is_none());
}

#[test]
fn the_confluence_token_only_goes_to_the_address_it_was_saved_for() {
    use crate::plugin::secret::{SecretStore, Token};
    let server = Server::start();
    server.set_reply("# Notes\n\nText.\n");
    let site = Server::start();
    let dir = TempDir::new();
    let (mut app, store) = app_with(&server, dir.path());
    finished_block(&app, "uptime", "up\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    run_jobs(&mut app);
    set_up_confluence(&mut app, "https://confluence.example.org", "", "pat-1");
    assert_eq!(store.kept(cu::SLOT).len(), 1);
    // Another address without a token: the old one is dropped.
    set_up_confluence(&mut app, &site.url(), "", "");
    assert!(store.kept(cu::SLOT).is_empty(), "the token is dropped");
    // A token left over without its address is never sent.
    let old = Token::new("pat-1").unwrap();
    store.set(cu::SLOT, cu::KEY_ATTR, "old", &old).unwrap();
    cf(&mut app, Cf::Upload);
    ui(&mut app, Msg::Confirm);
    run_jobs(&mut app);
    assert_eq!(site.connections(), 0, "nothing is sent");
    let note = card(&app).note.clone().expect("a note");
    assert!(note.error && note.text.contains("again"), "{}", note.text);
    // The card opened again finds the target in its file.
    ui(&mut app, Msg::Close);
    ui(&mut app, Msg::Open(None));
    assert_eq!(
        card(&app)
            .confluence
            .as_ref()
            .map(|target| target.space.as_str()),
        Some("OPS")
    );
}

#[test]
fn overwrite_never_writes_into_a_pipe_swapped_in() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = TempDir::new();
    let path = dir.join("doc.md");
    let pipe = dir.join("pipe");
    std::fs::write(&path, "old\n").unwrap();
    let name = std::ffi::CString::new(pipe.as_os_str().as_bytes()).unwrap();
    // SAFETY: a valid NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    // A reader holds the pipe open, so a write into it would go through.
    let mut reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe)
        .unwrap();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let (stop, path, pipe, spare) = (
            Arc::clone(&stop),
            path.clone(),
            pipe.clone(),
            dir.join("spare"),
        );
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                std::fs::rename(&path, &spare).unwrap();
                std::fs::rename(&pipe, &path).unwrap();
                std::fs::rename(&spare, &pipe).unwrap();
            }
        })
    };
    for _ in 0..20_000 {
        let _ = overwrite(&path, b"new\n");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    swapper.join().unwrap();
    let mut got = Vec::new();
    let _ = std::io::Read::read_to_end(&mut reader, &mut got);
    assert!(got.is_empty(), "{} bytes went into the pipe", got.len());
}

#[test]
fn switching_the_module_off_cancels_the_request_and_closes_the_card() {
    let server = Server::start();
    server.set_reply("# Partial answer that is long enough to come in pieces\n");
    let dir = TempDir::new();
    let (mut app, _) = app_with(&server, dir.path());
    finished_block(&app, "ls", "a\r\n", 0);
    ui(&mut app, Msg::Open(None));
    ui(&mut app, Msg::Generate);
    let flag = card(&app).cancel.clone().expect("a request is under way");

    let _ = app.switch_module("ai", false);
    assert!(flag.load(Ordering::Relaxed), "the request is cancelled");
    assert!(app.w.docs.is_none(), "the card is gone");
    run_jobs(&mut app);
    assert!(app.w.docs.is_none(), "its answer is dropped");
    ui(&mut app, Msg::Open(None));
    assert!(
        app.w.docs.is_none(),
        "it does not open while the module is off"
    );
}
