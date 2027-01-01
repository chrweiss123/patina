// SPDX-License-Identifier: GPL-3.0-or-later
//! The `relay` module on and off: its commands, menu entry, palette entries and settings page
//! come and go with it, its texts exist in both languages, what it ran stops and what it keeps
//! stays. The stop of the shares and of the remote end is tested beside their code
//! (`share/app.rs`, `paths/app.rs`).

use patina_commands::{Caller, RunError};
use patina_ids::{CommandId, ModuleId, MsgRef};

use crate::i18n::Lang;
use crate::settings_ui::{Category, Section};
use crate::view::ViewEvent;
use crate::App;

const COMMANDS: [&str; 3] = ["relay.share.pane", "relay.panel", "relay.stop"];

fn app() -> App {
    crate::test_env::app()
}

fn id(text: &str) -> CommandId {
    CommandId(text.to_owned())
}

fn palette_ids(app: &App) -> Vec<String> {
    crate::palette_entries::build(&app.palette_snapshot())
        .into_iter()
        .map(|entry| entry.id)
        .collect()
}

/// What the rows of the pane menu send, after a right click.
fn menu_messages(app: &mut App) -> Vec<crate::menu::Message> {
    let pane = app.focused().id;
    let _ = app.update(crate::Message::View(
        pane,
        ViewEvent::ContextMenu {
            position: iced::Point::new(10.0, 20.0),
            block: None,
        },
    ));
    let state = app.w.menu.take().expect("the menu opens");
    crate::menu::choices(&state, &app.keymap)
        .into_iter()
        .flatten()
        .collect()
}

fn page_shown(app: &mut App) -> bool {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let shown = dialog
        .pages_of(Section::Connections)
        .contains(&Category::Remote);
    assert_eq!(shown, dialog.page_on(Category::Remote));
    // The values of the page's section and the section itself come and go with the page.
    assert_eq!(
        shown,
        dialog.schema.item("sharing.guest_minutes").is_some(),
        "the settings section and the page come and go together"
    );
    shown
}

#[test]
fn the_module_brings_its_commands_and_no_table_row_is_left() {
    let manifest = super::MODULE.manifest();
    let ids: Vec<&str> = manifest
        .contributes
        .commands
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(ids, COMMANDS);
    assert!(
        crate::commands_table::ROWS
            .iter()
            .all(|row| row.owner != "relay"),
        "the rows moved into module.rs"
    );
}

#[test]
fn switching_relay_off_removes_it_everywhere_and_on_brings_it_back() {
    let mut app = app();
    let pane = app.focused().id;
    for command in COMMANDS {
        assert!(
            palette_ids(&app).contains(&format!("cmd:{command}")),
            "{command}"
        );
    }
    assert!(menu_messages(&mut app).contains(&crate::menu::Message::Share(pane)));
    assert!(palette_ids(&app).contains(&"settings:Relay & sharing".to_owned()));
    assert!(page_shown(&mut app));
    let _ = app.settings_message(crate::settings_ui::Message::SearchInput("relay".into()));
    assert!(app
        .settings_dialog
        .as_ref()
        .unwrap()
        .hits_pages()
        .any(|page| page == Category::Remote));
    app.settings_dialog = None;
    let _ = app.run_user_command("relay.panel");
    assert!(app.w.sidebar.shows(crate::sidebar::Panel::Remote));

    let _ = app.switch_module("relay", false);
    assert!(!app.modules.is_enabled("relay"));
    assert!(
        !app.w.sidebar.shows(crate::sidebar::Panel::Remote),
        "the panel closed"
    );
    // No command runs (the user is told), none is in the palette.
    let ctx = app.command_context(false);
    for command in COMMANDS {
        assert!(
            matches!(
                app.keymap.registry().resolve(&id(command), &ctx),
                Err(RunError::Disabled(_))
            ),
            "{command}"
        );
        assert!(
            !palette_ids(&app).contains(&format!("cmd:{command}")),
            "{command}"
        );
        let result = app.run_command_with(
            &id(command),
            &patina_commands::Args::new(),
            &Caller::User,
            &crate::command_rights::CommandRights,
        );
        assert!(matches!(result, Err(RunError::Disabled(_))), "{command}");
    }
    assert!(app.share.form.is_none() && !app.share.hub.active());
    assert_eq!(app.share_menu_entry(pane), None);
    assert!(!menu_messages(&mut app)
        .iter()
        .any(|m| matches!(m, crate::menu::Message::Share(_))));
    // The page is gone: from the palette, the tabs, a stale click and the search.
    assert!(!palette_ids(&app).contains(&"settings:Relay & sharing".to_owned()));
    assert!(!page_shown(&mut app));
    let _ = app.settings_message(crate::settings_ui::Message::Select(Category::Remote));
    assert_ne!(
        app.settings_dialog.as_ref().unwrap().category,
        Category::Remote
    );
    let _ = app.settings_message(crate::settings_ui::Message::SearchInput("relay".into()));
    assert!(app
        .settings_dialog
        .as_ref()
        .unwrap()
        .hits_pages()
        .all(|page| page != Category::Remote));
    // Nothing of it runs: no timer, no paired device offered to open a shell on.
    assert!(app.remote_shells_devices().is_empty());
    app.settings_dialog = None;

    let _ = app.switch_module("relay", true);
    for command in COMMANDS {
        assert!(
            palette_ids(&app).contains(&format!("cmd:{command}")),
            "{command}"
        );
    }
    assert!(menu_messages(&mut app).contains(&crate::menu::Message::Share(pane)));
    assert!(page_shown(&mut app));
}

#[test]
fn an_open_settings_window_loses_the_remote_page_and_the_tab_of_it() {
    let mut app = app();
    app.open_settings();
    let _ = app.settings_message(crate::settings_ui::Message::Select(Category::Remote));
    assert_eq!(
        app.settings_dialog.as_ref().unwrap().category,
        Category::Remote
    );
    let _ = app.switch_module("relay", false);
    let dialog = app.settings_dialog.as_ref().unwrap();
    assert_ne!(
        dialog.category,
        Category::Remote,
        "the page shown went with it"
    );
    assert!(!dialog
        .pages_of(Section::Connections)
        .contains(&Category::Remote));
    let _ = app.switch_module("relay", true);
    assert!(app
        .settings_dialog
        .as_ref()
        .unwrap()
        .pages_of(Section::Connections)
        .contains(&Category::Remote));
}

#[test]
fn the_texts_of_the_module_are_in_both_languages() {
    let app = app();
    let module = ModuleId("relay".to_owned());
    for command in COMMANDS {
        let msg = MsgRef::new(&format!("cmd-{}", command.replace('.', "-")));
        let en = app.modules.text(Lang::En, &module, &msg);
        let de = app.modules.text(Lang::De, &module, &msg);
        assert_ne!(en, msg.as_str(), "{command}");
        assert_ne!(de, msg.as_str(), "{command}");
        assert_ne!(en, de, "{command}");
    }
    assert_eq!(
        app.modules
            .text(Lang::De, &module, &MsgRef::new("cmd-relay-stop")),
        "Not-Aus: alle Fernverbindungen und Freigaben beenden"
    );
}

#[test]
fn off_ends_a_pairing_and_the_question_and_forgets_the_key_but_keeps_the_devices_and_relays() {
    let mut app = app();
    let registry = app.remote_devices.registry().clone();
    registry
        .install_identity(crate::remote::paths::endpoint::tests::copy(0))
        .unwrap();
    crate::remote::devices::access::tests::pair(&registry, 1, patina_link::TrustLevel::Own);
    app.remote_paths
        .paths
        .relays
        .push(crate::remote::paths::relays::tests::relay("home"));
    assert!(registry.identity().is_some());
    let _ = app.switch_module("relay", false);
    assert!(
        registry.identity().is_none(),
        "the device key left the memory"
    );
    assert!(app.remote_devices.asked.is_none());
    assert_eq!(registry.list().len(), 1, "the paired device stays");
    assert_eq!(app.remote_paths.paths.relays.len(), 1, "the relay stays");
    // The timers do nothing while it is off: no key is read, nothing starts.
    assert_eq!(
        app.remote_paths_message(crate::remote::paths::app::Msg::Tick)
            .units(),
        0
    );
}

#[test]
fn the_session_service_stays_down_for_a_module_that_is_off_in_the_file() {
    let dir = crate::test_dir::TempDir::new();
    let file = dir.path().join(crate::modules::store::FILE);
    assert!(
        !crate::modules::store::switched_off(&file, "relay"),
        "no file: on"
    );
    std::fs::write(
        &file,
        "version = 1\n\n[modules]\n\"relay\" = false\n\"clipboard\" = true\n",
    )
    .unwrap();
    assert!(crate::modules::store::switched_off(&file, "relay"));
    assert!(!crate::modules::store::switched_off(&file, "clipboard"));
    assert!(!crate::modules::store::switched_off(&file, "tunnels"));
    // A file that cannot be used counts as no choice, and stays where it is.
    std::fs::write(&file, "version = 7\n[modules]\n\"relay\" = false\n").unwrap();
    assert!(!crate::modules::store::switched_off(&file, "relay"));
    assert!(file.exists(), "the service only reads");
}

/// 2.4.0 offered "Show remote access" and the emergency stop whatever the policy said. They
/// only show and end things, so a policy that closes the relays (and the direct path) must not
/// refuse them to the user; a plugin or script still needs the relay right.
#[test]
fn the_emergency_stop_and_the_panel_stay_open_to_the_user_under_a_policy_against_relays() {
    use crate::policy::{set_policy_for_test, Policy};
    for deny in [
        &["remote.relay.connect"][..],
        &["remote.relay.connect", "remote.direct"][..],
    ] {
        let mut app = app();
        set_policy_for_test(Policy::denying(deny));
        for command in ["relay.stop", "relay.panel"] {
            let run = |app: &mut App, caller: &Caller, allow: bool| {
                app.run_command_with(
                    &id(command),
                    &patina_commands::Args::new(),
                    caller,
                    &|_: &Caller, _: &patina_ids::Right| allow,
                )
            };
            let result = run(&mut app, &Caller::User, false);
            assert!(result.is_ok(), "{command} under {deny:?}: {result:?}");
            let plugin = Caller::Plugin(patina_ids::PluginId("demo".to_owned()));
            assert!(
                run(&mut app, &plugin, false).is_err(),
                "{command}: a plugin needs the right"
            );
        }
        set_policy_for_test(Policy::unrestricted());
    }
}

/// "Share pane…" is the right `share.start`, not `ssh.share` (that is the sharing of ssh
/// connections, a different feature): a policy against one must not decide for the other.
#[test]
fn sharing_a_pane_follows_the_sharing_right_and_not_the_ssh_connection_right() {
    use crate::policy::{set_policy_for_test, Policy};
    let run = |deny: &[&str]| {
        let mut app = app();
        set_policy_for_test(Policy::denying(deny));
        let result = app.run_command_with(
            &id("relay.share.pane"),
            &patina_commands::Args::new(),
            &Caller::User,
            &crate::command_rights::CommandRights,
        );
        set_policy_for_test(Policy::unrestricted());
        result.is_ok()
    };
    assert!(
        run(&["ssh.share"]),
        "no ssh connection sharing, pane sharing still open"
    );
    assert!(!run(&["share.start"]), "no sharing: the command is refused");
    assert!(!run(&["share.*"]));
}

/// What the policy closes is not in the palette (2.x hid "Share pane…" where sharing was not
/// allowed); the emergency stop and the panel stay.
#[test]
fn the_palette_leaves_out_what_the_policy_closes_but_keeps_the_emergency_stop() {
    use crate::policy::{set_policy_for_test, Policy};
    let app = app();
    let ids = palette_ids(&app);
    assert!(ids.contains(&"cmd:relay.share.pane".to_owned()));
    set_policy_for_test(Policy::denying(&["share.start", "remote.relay.connect"]));
    let ids = palette_ids(&app);
    set_policy_for_test(Policy::unrestricted());
    assert!(!ids.contains(&"cmd:relay.share.pane".to_owned()));
    assert!(ids.contains(&"cmd:relay.stop".to_owned()));
    assert!(ids.contains(&"cmd:relay.panel".to_owned()));
}
