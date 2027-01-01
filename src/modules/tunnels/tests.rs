// SPDX-License-Identifier: GPL-3.0-or-later
//! The `tunnels` module on and off: its commands, menu entries, palette entries, header pill and
//! settings pages (Tunnels and VPN) come and go with it, its texts exist in both languages, the
//! VPN of a pane ends and what it keeps stays. The stop of the ssh tunnels (a fake ssh) is
//! tested beside their code (`app.rs`).

use patina_commands::{Caller, RunError};
use patina_ids::{CommandId, ModuleId, MsgRef};

use crate::i18n::Lang;
use crate::settings_ui::{Category, Section};
use crate::view::ViewEvent;
use crate::App;

const COMMANDS: [&str; 2] = ["tunnels.list", "tunnels.vpn"];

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

/// An app with one tunnel and one VPN profile set up.
fn app_with_both() -> App {
    let mut app = app();
    app.settings.tunnels.list = vec![crate::tunnels::Tunnel {
        name: "db".into(),
        kind: crate::tunnels::Kind::Socks,
        host: "db".into(),
        listen: 1080,
        ..crate::tunnels::Tunnel::default()
    }];
    app.vpn.profiles = vec![crate::vpn::Profile {
        name: "office".into(),
        ..crate::vpn::file::tests::sample()
    }];
    app
}

fn pages_shown(app: &mut App) -> (bool, bool) {
    app.open_settings();
    let dialog = app.settings_dialog.as_ref().expect("the settings open");
    let pages = dialog.pages_of(Section::Connections);
    (
        pages.contains(&Category::Tunnels),
        pages.contains(&Category::Vpn),
    )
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
            .all(|row| row.owner != "tunnels" && !row.id.starts_with("vpn.")),
        "the rows moved into module.rs"
    );
}

#[test]
fn switching_tunnels_off_removes_it_everywhere_and_on_brings_it_back() {
    let mut app = app_with_both();
    let pane = app.focused().id;
    assert!(palette_ids(&app).contains(&"cmd:tunnels.list".to_owned()));
    assert!(palette_ids(&app).contains(&"vpn:start:office".to_owned()));
    assert!(palette_ids(&app).contains(&"tunnel:start:db".to_owned()));
    let menu = menu_messages(&mut app);
    assert!(menu.contains(&crate::menu::Message::Tunnels(pane)));
    assert!(menu.contains(&crate::menu::Message::Vpn(pane)));
    assert!(app.tunnel_pill().is_some());
    assert_eq!(pages_shown(&mut app), (true, true));
    app.settings_dialog = None;

    let _ = app.switch_module("tunnels", false);
    assert!(!app.modules.is_enabled("tunnels"));
    let ctx = app.command_context(false);
    for command in COMMANDS {
        assert!(
            matches!(
                app.keymap.registry().resolve(&id(command), &ctx),
                Err(RunError::Disabled(_))
            ),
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
    let ids = palette_ids(&app);
    for gone in [
        "cmd:tunnels.list",
        "cmd:tunnels.vpn",
        "vpn:start:office",
        "tunnel:start:db",
    ] {
        assert!(!ids.contains(&gone.to_owned()), "{gone}");
    }
    assert!(!ids.contains(&"settings:Tunnels".to_owned()));
    assert!(!ids.contains(&"settings:VPN".to_owned()));
    assert!(
        ids.contains(&"settings:Relay & sharing".to_owned()),
        "the others stay"
    );
    let menu = menu_messages(&mut app);
    assert!(!menu.contains(&crate::menu::Message::Tunnels(pane)));
    assert!(!menu.contains(&crate::menu::Message::Vpn(pane)));
    assert!(
        app.tunnel_pill().is_none(),
        "the pill of the header bar is gone"
    );
    assert_eq!(pages_shown(&mut app), (false, false));
    // A stale click on a page of it, and a search, do not bring the page back.
    for page in [Category::Tunnels, Category::Vpn] {
        let _ = app.settings_message(crate::settings_ui::Message::Select(page));
        assert_ne!(app.settings_dialog.as_ref().unwrap().category, page);
    }
    app.settings_dialog = None;
    // The data stays.
    assert_eq!(app.settings.tunnels.list.len(), 1);
    assert_eq!(app.vpn.profiles.len(), 1);

    let _ = app.switch_module("tunnels", true);
    assert!(palette_ids(&app).contains(&"cmd:tunnels.list".to_owned()));
    assert!(palette_ids(&app).contains(&"vpn:start:office".to_owned()));
    assert!(menu_messages(&mut app).contains(&crate::menu::Message::Vpn(pane)));
    assert_eq!(pages_shown(&mut app), (true, true));
}

#[test]
fn off_gives_a_pane_in_a_vpn_a_plain_shell_and_no_vpn_starts_while_it_is_off() {
    let mut app = app_with_both();
    let old = app.focused().id;
    app.focused_mut().vpn = Some(crate::vpn_app::PaneVpn::failed("office", "no answer"));
    let _ = app.switch_module("tunnels", false);
    let _ = app.take_command_tasks();
    let pane = app.focused();
    assert!(pane.vpn.is_none(), "the VPN ended");
    assert_ne!(pane.id, old, "with the old shell");
    assert!(pane.is_local_shell());
    // No VPN starts, by whichever way.
    let _ = app.update(crate::Message::Vpn(crate::vpn_app::Msg::Start(
        "office".into(),
    )));
    assert_eq!(app.vpn_menu_entry(app.focused().id), None);
    assert_eq!(app.palette_vpn(), (Vec::new(), None));
    let _ = app.switch_module("tunnels", true);
    assert_eq!(
        app.vpn_menu_entry(app.focused().id),
        Some(false),
        "offered again"
    );
}

#[test]
fn the_texts_of_the_module_are_in_both_languages() {
    let app = app();
    let module = ModuleId("tunnels".to_owned());
    for message in [
        "cmd-tunnels-list",
        "cmd-tunnels-vpn",
        "notice-vpn-ended-one",
    ] {
        let msg = MsgRef::new(message);
        let en = app.modules.text(Lang::En, &module, &msg);
        let de = app.modules.text(Lang::De, &module, &msg);
        assert_ne!(en, message);
        assert_ne!(de, message);
        assert_ne!(en, de, "{message}");
    }
    assert_eq!(
        app.modules
            .text(Lang::De, &module, &MsgRef::new("cmd-tunnels-list")),
        "SSH-Tunnel …"
    );
    let many = MsgRef::new("notice-vpn-ended");
    assert_eq!(
        app.modules.shown_count(&module, &many, 3),
        "3 panes had a VPN: they have plain shells again."
    );
}
