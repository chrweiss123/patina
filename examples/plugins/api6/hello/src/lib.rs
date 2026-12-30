// SPDX-License-Identifier: MIT OR Apache-2.0
//! The smallest plugin of API 6: a sidebar view with a button, a command that greets, and a
//! status bar item with the number of greetings (kept in the plugin's store).

use patina_plugin_sdk::*;

struct Hello;

fn error(message: &str) -> Error {
    Error {
        code: ErrorCode::Failed,
        message: message.to_owned(),
    }
}

/// The number of greetings so far.
fn greetings() -> u32 {
    match store::get("greetings") {
        Ok(Some(bytes)) => bytes.try_into().map(u32::from_le_bytes).unwrap_or(0),
        _ => 0,
    }
}

fn greet() -> Result<(), Error> {
    let n = greetings() + 1;
    store::set("greetings", &n.to_le_bytes())?;
    toast::show(Level::Info, "Hello from a plugin!")?;
    docks::refresh("hello.status")
}

impl Guest for Hello {
    fn init() -> Result<(), Error> {
        let mut c = contributions();
        c.views.push(SidebarView {
            id: "main".into(),
            title: "view-main".into(),
            icon: None,
            default_dock: DockSide::Left,
            min_width: 240,
        });
        c.commands.push(Command {
            id: "greet".into(),
            title: "cmd-greet".into(),
            category: "hello".into(),
            args: vec![],
            applies: String::new(),
            right: None,
        });
        c.bar_items.push(BarItem {
            id: "status".into(),
            bar: Bar::StatusBar,
            title: "status-greets".into(),
            applies: String::new(),
            default_on: true,
            order: 0,
            content: ItemContent::View("status".into()),
        });
        docks::register(&c)
    }

    fn on_event(_: Event) -> Result<(), Error> {
        Ok(())
    }

    fn on_command(id: String, _: Vec<(String, String)>) -> Result<(), Error> {
        match id.as_str() {
            "greet" => greet(),
            _ => Err(error("unknown command")),
        }
    }

    fn on_ui(_: String, event: UiEvent) -> Result<(), Error> {
        match event {
            UiEvent::Click(t) if t.id == "greet" => greet(),
            _ => Ok(()),
        }
    }

    fn view(id: String, _: ViewSize) -> Result<TreeChange, Error> {
        let mut ui = Ui::new();
        let root = match id.as_str() {
            "main" => {
                let title = ui.styled("Hello from Patina", Color::Accent, true);
                let count = ui.text(&format!("Greetings: {}", greetings()));
                let button = ui.button("greet", "Say hello");
                ui.column(vec![title, count, button])
            }
            "status" => ui.badge(&format!("{} greetings", greetings()), Color::Info),
            _ => return Err(error("unknown view")),
        };
        Ok(TreeChange::Full(ui.finish(root)))
    }

    fn pane(_: String, _: u64, _: ViewSize) -> Result<TreeChange, Error> {
        Ok(TreeChange::Unchanged)
    }

    fn marks(_: String) -> Result<Vec<Mark>, Error> {
        Ok(vec![])
    }

    fn hover(_: String, _: HoverCtx) -> Result<Card, Error> {
        Err(error("no hover cards"))
    }

    fn settings_changed(_: String, _: Value) -> Result<(), Error> {
        Ok(())
    }
}

export_plugin!(Hello);
