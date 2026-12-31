// SPDX-License-Identifier: GPL-3.0-or-later
//! The file dialog of a plugin (API 7.1) end to end: a Lua plugin calls `patina.files`, the UI
//! thread opens the card, the test plays the user, and the plugin hears the answer. Nothing
//! touches the real home folder; the files live in a private temporary folder.

use std::time::{Duration, Instant};

use patina_ids::PluginId;
use patina_plugin_host::wit::patina::plugin::types as wit;
use patina_plugin_host::Call;

use super::api::{FileAsk, Request};
use super::tests::{app, install, package, start, WAIT};
use super::tests_71::manifest_71;
use crate::file_dialog::{self, Msg, Step};
use crate::modal::Modal;
use crate::test_dir::TempDir;
use crate::App;

const SCRIPT: &str = r#"
function init()
  patina.docks.register{ commands = {
    {id = "open", title = "t", category = "demo"},
    {id = "save", title = "t", category = "demo"},
    {id = "take", title = "t", category = "demo"},
  } }
end
function on_command(id, args)
  if id == "take" then
    patina.toast.show("info", "took:" .. tostring(patina.files.take("r1")))
    return
  end
  local ok, err
  if id == "open" then
    ok, err = pcall(patina.files.open, "r1", "Pick the table", {"csv"})
  else
    ok, err = pcall(patina.files.save, "r2", "Save the table", "table.csv", "a,b\n1,2\n")
  end
  patina.toast.show("info", "result:" .. tostring(ok) .. ":" .. (type(err) == "table" and err.message or tostring(err)))
end
function on_event(e)
  patina.toast.show("info", e.kind .. ":" .. e.data)
end
"#;

/// Installs the plugin with `rights` (the dialog's right among them or not).
fn plugin(app: &mut App, data: &TempDir, id: &str, with_right: bool) {
    let mut rights = vec!["dock.command", "ui.toast"];
    if with_right {
        rights.push("files.dialog");
    }
    let manifest = manifest_71(
        id,
        &rights,
        &[],
        "\n[docks]\ncommand = [\"open\", \"save\", \"take\"]\n",
    );
    install(app, data, &package(&manifest, SCRIPT), &rights).expect("installed");
    start(app, id).expect("runs");
    handle_requests(app);
}

/// The UI thread's part: takes the requests of the plugins; the texts of their toasts.
pub(super) fn handle_requests(app: &mut App) -> Vec<String> {
    let mut toasts = Vec::new();
    for request in app.plugins.take_requests() {
        if let Request::Toast { text, .. } = &request {
            toasts.push(text.clone());
        }
        let _ = app.plugin_request_handle(request);
    }
    toasts
}

/// Makes `call` on the plugin's worker while this thread answers its requests, as the UI thread
/// does; the toasts the plugin showed.
fn drive(app: &mut App, plugin: &str, call: Call) -> Vec<String> {
    let (toasts, result) = drive_result(app, plugin, call);
    result.expect("the call ran");
    toasts
}

fn drive_result(
    app: &mut App,
    plugin: &str,
    call: Call,
) -> (
    Vec<String>,
    Result<patina_plugin_host::Reply, patina_plugin_host::CallError>,
) {
    let runtime = app.plugins.runtime_handle().expect("a worker");
    let id = PluginId(plugin.to_owned());
    let worker = std::thread::spawn(move || runtime.call(&id, call, WAIT));
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut toasts = Vec::new();
    while !worker.is_finished() {
        toasts.extend(handle_requests(app));
        assert!(Instant::now() < deadline, "the plugin did not answer");
        std::thread::sleep(Duration::from_millis(5));
    }
    let result = worker.join().expect("no panic");
    toasts.extend(handle_requests(app));
    (toasts, result)
}

pub(super) fn command(app: &mut App, plugin: &str, id: &str) -> Vec<String> {
    drive(
        app,
        plugin,
        Call::Command {
            id: id.to_owned(),
            args: vec![],
        },
    )
}

/// The events waiting for plugins, as (plugin, kind, data).
fn events(app: &mut App) -> Vec<(String, String, String)> {
    app.plugins
        .due_events()
        .into_iter()
        .map(|(id, e)| (id.0, e.kind, e.data))
        .collect()
}

/// Hands every waiting event to its plugin; the toasts it shows for them.
fn deliver(app: &mut App) -> Vec<String> {
    let mut toasts = Vec::new();
    for (id, event) in app.plugins.due_events() {
        toasts.extend(drive(app, &id.0, Call::Event(event)));
    }
    toasts
}

/// The user types `path` and presses the button; `answer` is what the read or write found.
fn choose(app: &mut App, path: &std::path::Path, replace: bool) -> Step {
    let state = app.w.file_dialog.as_mut().expect("a dialog is open");
    state.path = path.display().to_string();
    let _ = app.file_dialog_message(if replace { Msg::Replace } else { Msg::Submit });
    let state = app
        .w
        .file_dialog
        .as_ref()
        .expect("still open until it is done");
    let job = state.job(None, replace).expect("a good path");
    let done = file_dialog::run(job);
    let step = app.w.file_dialog.as_ref().map(|d| d.step);
    let _ = app.file_dialog_message(Msg::Done(done));
    step.expect("open")
}

#[test]
fn a_plugin_without_the_right_gets_no_dialog() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    plugin(&mut app, &data, "norights", false);
    // The interface is not there for a plugin without the right: the call fails as a whole.
    let (_, result) = drive_result(
        &mut app,
        "norights",
        Call::Command {
            id: "open".to_owned(),
            args: vec![],
        },
    );
    assert!(
        matches!(result, Err(patina_plugin_host::CallError::Plugin(ref e)) if e.code == wit::ErrorCode::Denied),
        "{result:?}"
    );
    assert!(app.w.file_dialog.is_none());
    // Even a request that got past the gate finds no dialog for a plugin without the right.
    let (reply, answer) = std::sync::mpsc::sync_channel(1);
    let _ = app.plugin_request_handle(Request::File {
        plugin: PluginId("norights".to_owned()),
        ask: FileAsk::Open {
            id: "x".into(),
            title: "t".into(),
            extensions: vec![],
        },
        reply,
    });
    let answered = answer
        .recv_timeout(Duration::from_secs(5))
        .expect("an answer");
    assert!(matches!(answered, Err(e) if e.code == wit::ErrorCode::Denied));
    assert!(app.w.file_dialog.is_none());
}

#[test]
fn a_suggested_name_with_hidden_or_reordering_characters_gets_no_dialog() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    plugin(&mut app, &data, "spoofer", true);
    for name in ["report\u{202E}txt.exe", "a\u{200B}b.csv", "a\u{2066}b"] {
        let (reply, answer) = std::sync::mpsc::sync_channel(1);
        let _ = app.plugin_request_handle(Request::File {
            plugin: PluginId("spoofer".to_owned()),
            ask: FileAsk::Save {
                id: "x".into(),
                title: "t".into(),
                suggested: name.to_owned(),
                data: vec![],
            },
            reply,
        });
        let answered = answer.recv_timeout(Duration::from_secs(5)).expect("answer");
        assert!(
            matches!(answered, Err(e) if e.code == wit::ErrorCode::Denied),
            "{name:?}"
        );
        assert!(app.w.file_dialog.is_none());
    }
}

#[test]
fn open_hands_the_file_to_the_plugin_once_and_never_names_the_folder() {
    let data = TempDir::sub("patina");
    let files = TempDir::sub("files");
    let mut app = app(&data);
    plugin(&mut app, &data, "reader", true);
    let table = files.join("table.csv");
    std::fs::write(&table, "x,y\n").unwrap();
    let toasts = command(&mut app, "reader", "open");
    assert!(toasts.iter().any(|t| t == "result:true:nil"), "{toasts:?}");
    assert!(app.is_open(Modal::FileDialog));
    assert_eq!(app.top_modal(false), Some(Modal::FileDialog));
    // Nothing is read before the user chose.
    assert!(events(&mut app).is_empty());
    assert_eq!(choose(&mut app, &table, false), Step::Working);
    assert!(!app.is_open(Modal::FileDialog));
    let mut heard = deliver(&mut app);
    heard.extend(command(&mut app, "reader", "take"));
    let heard = heard.join("\n");
    assert!(
        heard.contains(r#""name":"table.csv""#) && heard.contains(r#""ok":true"#),
        "{heard}"
    );
    assert!(
        heard.contains(r#""size":4"#) && heard.contains("took:x,y"),
        "{heard}"
    );
    assert!(
        !heard.contains(files.path().to_str().unwrap()),
        "the plugin never hears the folder: {heard}"
    );
    // Once: the second take finds nothing.
    let again = command(&mut app, "reader", "take");
    assert!(again.iter().any(|t| t == "took:nil"), "{again:?}");
}

#[test]
fn a_wrong_file_leaves_the_dialog_open_and_the_plugin_unheard() {
    let data = TempDir::sub("patina");
    let files = TempDir::sub("files");
    let mut app = app(&data);
    plugin(&mut app, &data, "reader2", true);
    let _ = command(&mut app, "reader2", "open");
    // The wrong ending, a missing file and a file over 4 MiB: the card says why, nothing else.
    let wrong = files.join("table.txt");
    std::fs::write(&wrong, "x").unwrap();
    let big = files.join("big.csv");
    std::fs::write(&big, vec![b'x'; file_dialog::MAX_FILE + 1]).unwrap();
    for path in [wrong, files.join("none.csv"), big] {
        let _ = choose(&mut app, &path, false);
        let state = app.w.file_dialog.as_ref().expect("still open");
        assert_eq!(state.step, Step::Choose);
        assert!(state.note.is_some(), "{path:?}");
    }
    assert!(events(&mut app).is_empty(), "the plugin heard nothing");
    // Cancel: told, with no name.
    let _ = app.file_dialog_message(Msg::Cancel);
    assert!(app.w.file_dialog.is_none());
    let ev = events(&mut app);
    assert_eq!(ev.len(), 1);
    assert_eq!(ev[0].1, "file.chosen");
    assert!(ev[0].2.contains(r#""ok":false"#) && ev[0].2.contains(r#""name":"""#));
    let took = command(&mut app, "reader2", "take");
    assert!(took.iter().any(|t| t == "took:nil"), "{took:?}");
}

#[test]
fn save_asks_before_it_replaces_and_cancel_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let data = TempDir::sub("patina");
    let files = TempDir::sub("files");
    let mut app = app(&data);
    plugin(&mut app, &data, "writer", true);
    let out = files.join("out.csv");
    let _ = command(&mut app, "writer", "save");
    let state = app.w.file_dialog.as_ref().expect("the dialog");
    // The offered name is only a suggestion in the field.
    assert_eq!(state.path, "~/table.csv");
    assert_eq!(choose(&mut app, &out, false), Step::Working);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "a,b\n1,2\n");
    assert_eq!(
        std::fs::metadata(&out).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let heard = deliver(&mut app).join("\n");
    assert!(
        heard.contains(r#""kind":"save""#) && heard.contains(r#""name":"out.csv""#),
        "{heard}"
    );
    assert!(!heard.contains(files.path().to_str().unwrap()), "{heard}");
    // The file is there: the card asks, nothing is replaced yet.
    std::fs::write(&out, "mine").unwrap();
    let _ = command(&mut app, "writer", "save");
    assert_eq!(choose(&mut app, &out, false), Step::Working);
    assert_eq!(app.w.file_dialog.as_ref().unwrap().step, Step::Replace);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "mine");
    assert!(events(&mut app).is_empty());
    // Back, and Cancel: the file is as it was and the plugin is told no.
    let _ = app.file_dialog_message(Msg::Back);
    assert_eq!(app.w.file_dialog.as_ref().unwrap().step, Step::Choose);
    let _ = app.file_dialog_message(Msg::Cancel);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "mine");
    let ev = events(&mut app);
    assert!(ev.len() == 1 && ev[0].2.contains(r#""ok":false"#), "{ev:?}");
    // Yes: replaced.
    let _ = command(&mut app, "writer", "save");
    let _ = choose(&mut app, &out, false);
    assert_eq!(choose(&mut app, &out, true), Step::Working);
    assert!(app.w.file_dialog.is_none());
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "a,b\n1,2\n");
    let ev = events(&mut app);
    assert!(ev.len() == 1 && ev[0].2.contains(r#""ok":true"#), "{ev:?}");
}

#[test]
fn one_dialog_at_a_time_and_four_a_minute() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    plugin(&mut app, &data, "eager", true);
    let first = command(&mut app, "eager", "open");
    assert!(first.iter().any(|t| t == "result:true:nil"));
    // The second finds the first open: refused, and the first is untouched.
    let second = command(&mut app, "eager", "save");
    assert!(
        second
            .iter()
            .any(|t| t.starts_with("result:false") && t.contains("another dialog")),
        "{second:?}"
    );
    assert_eq!(app.w.file_dialog.as_ref().unwrap().id, "r1");
    // Four calls a minute (the refused one counted): the fifth is over the limit.
    let _ = app.file_dialog_message(Msg::Cancel);
    let _ = command(&mut app, "eager", "open");
    let _ = app.file_dialog_message(Msg::Cancel);
    let fourth = command(&mut app, "eager", "open");
    assert!(fourth.iter().any(|t| t == "result:true:nil"), "{fourth:?}");
    let _ = app.file_dialog_message(Msg::Cancel);
    let fifth = command(&mut app, "eager", "open");
    assert!(
        fifth
            .iter()
            .any(|t| t.starts_with("result:false") && t.contains("too many")),
        "{fifth:?}"
    );
    assert!(app.w.file_dialog.is_none());
}

#[test]
fn another_question_blocks_a_dialog_and_a_stopped_plugin_loses_its_dialog() {
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    plugin(&mut app, &data, "polite", true);
    app.w.link_confirm = Some(crate::linkcard::Pending::new(
        "x",
        "https://example.org/",
        crate::hyperlinks::Why::TextDiffers,
    ));
    let toasts = command(&mut app, "polite", "open");
    assert!(
        toasts.iter().any(|t| t.starts_with("result:false")),
        "{toasts:?}"
    );
    assert!(app.w.file_dialog.is_none());
    app.w.link_confirm = None;
    let _ = command(&mut app, "polite", "open");
    assert!(app.w.file_dialog.is_some());
    app.plugins.stop("polite");
    app.plugin_drop_gone_file_dialog();
    assert!(app.w.file_dialog.is_none());
    assert!(
        events(&mut app).is_empty(),
        "a stopped plugin hears nothing"
    );
}

#[test]
fn escape_cancels_and_the_dialog_takes_the_keys_first() {
    use iced::keyboard::{key::Named, Key, Modifiers};
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    plugin(&mut app, &data, "keys", true);
    let _ = command(&mut app, "keys", "open");
    let _ = app.modal_key(
        Modal::FileDialog,
        &Key::Named(Named::Escape),
        Modifiers::empty(),
        None,
        true,
    );
    assert!(app.w.file_dialog.is_none());
    let ev = events(&mut app);
    assert!(ev.len() == 1 && ev[0].2.contains(r#""ok":false"#), "{ev:?}");
}

#[test]
fn a_command_that_no_user_started_does_not_open_a_view_without_dock_open() {
    let script = r#"
function init()
  patina.docks.register{
    views = {{id = "main", title = "t", dock = "left"}},
    commands = {{id = "go", title = "t", category = "demo"}},
  }
end
function view(id, size) return ui.column{ ui.text("board") } end
function on_command(id)
  local ok = pcall(patina.docks.open_view, "main")
  patina.toast.show("info", "open:" .. tostring(ok))
end
"#;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["dock.sidebar", "dock.command", "ui.toast"];
    let manifest = manifest_71(
        "nodock",
        &rights,
        &[],
        "\n[docks]\nsidebar = [\"main\"]\ncommand = [\"go\"]\n",
    );
    install(&mut app, &data, &package(&manifest, script), &rights).expect("installed");
    start(&mut app, "nodock").expect("runs");
    handle_requests(&mut app);
    let go = |app: &mut App, by_user: bool| {
        let (id, args) = ("go".to_owned(), Vec::new());
        let call = if by_user {
            Call::Command { id, args }
        } else {
            Call::PluginCommand { id, args }
        };
        drive(app, "nodock", call)
    };
    assert_eq!(
        go(&mut app, true),
        ["open:true"],
        "a click or key may open it"
    );
    assert_eq!(
        go(&mut app, false),
        ["open:false"],
        "a command that a plugin or a script started needs dock.open"
    );
}

#[test]
fn a_plugin_cannot_run_commands_without_end() {
    let script = r#"
function init()
  patina.docks.register{ commands = {{id = "go", title = "t", category = "demo"}, {id = "noop", title = "t", category = "demo"}} }
end
function on_command(id)
  if id ~= "go" then return end
  local n = 0
  for i = 1, 40 do
    if pcall(patina.commands.run, "plugin.runner.noop") then n = n + 1 end
  end
  patina.toast.show("info", "ran:" .. n)
end
"#;
    let data = TempDir::sub("patina");
    let mut app = app(&data);
    let rights = ["commands.run", "dock.command", "ui.toast"];
    let manifest = manifest_71(
        "runner",
        &rights,
        &[],
        "\n[docks]\ncommand = [\"go\", \"noop\"]\n",
    );
    install(&mut app, &data, &package(&manifest, script), &rights).expect("installed");
    start(&mut app, "runner").expect("runs");
    handle_requests(&mut app);
    assert_eq!(command(&mut app, "runner", "go"), ["ran:20"]);
}
