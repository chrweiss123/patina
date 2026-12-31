// SPDX-License-Identifier: GPL-3.0-or-later
//! Customise mode: the operations (by drag and by key), the file, the items of modules that are
//! off, the head bar's order, the German texts and the app around it.

use iced::keyboard::{key::Named, Key, Modifiers};
use iced::Point;
use patina_docks::{ActiveContributions, Bar, BarLayout, ItemRef};
use patina_ids::ModuleId;

use super::items;
use super::*;
use crate::bars_store::{self, Place, Stored};
use crate::i18n::{self, Lang};
use crate::test_dir::TempDir;

fn r(owner: &str, item: &str) -> ItemRef {
    ItemRef {
        owner: ModuleId(owner.to_owned()),
        item: item.to_owned(),
    }
}

fn active(off: &[&str]) -> ActiveContributions {
    let mut a = ActiveContributions::default();
    items::add_to(&mut a, |owner| !off.contains(&owner));
    a
}

fn entries(a: &ActiveContributions) -> Vec<Entry> {
    Bar::ALL
        .into_iter()
        .flat_map(|bar| a.bar_items(bar).iter().map(move |i| (bar, i)))
        .map(|(bar, i)| Entry {
            r: ItemRef {
                owner: i.owner.clone(),
                item: i.value.id.clone(),
            },
            bar,
            title: i.value.id.clone(),
            group: i.owner.as_str().to_owned(),
            rank: 1,
            tone: None,
        })
        .collect()
}

/// A state over the built-in items with nothing stored yet.
struct Rig {
    state: State,
    stored: Stored,
    active: ActiveContributions,
}

impl Rig {
    fn new() -> Rig {
        Rig::without(&[])
    }

    fn without(off: &[&str]) -> Rig {
        let active = active(off);
        let mut rig = Rig {
            state: State::default(),
            stored: Stored::default(),
            active,
        };
        rig.state.entries = entries(&rig.active);
        rig.sync();
        rig
    }

    fn sync(&mut self) {
        self.state.refresh(&Ctx {
            stored: &mut self.stored,
            active: &self.active,
        });
    }

    fn update(&mut self, msg: Msg) -> Outcome {
        self.state.update(
            msg,
            &mut Ctx {
                stored: &mut self.stored,
                active: &self.active,
            },
        )
    }

    fn nav(&mut self, nav: Nav) -> bool {
        self.state.nav(
            nav,
            &mut Ctx {
                stored: &mut self.stored,
                active: &self.active,
            },
        )
    }

    fn bar(&self, bar: Bar) -> Vec<String> {
        self.state
            .layout
            .bar(bar)
            .iter()
            .map(|r| r.item.clone())
            .collect()
    }

    fn drag(&mut self, r: &ItemRef, hover: Option<(Bar, usize)>) -> Outcome {
        let _ = self.update(Msg::Shell(ShellMsg::DragMove {
            payload: payload_of(r),
            pos: Point::new(10.0, 10.0),
        }));
        let _ = self.update(Msg::Hover(hover));
        self.update(Msg::Shell(ShellMsg::DragEnd {
            payload: payload_of(r),
            pos: Point::new(10.0, 10.0),
        }))
    }
}

#[test]
fn the_defaults_are_the_bars_as_they_always_were() {
    let rig = Rig::new();
    assert_eq!(
        rig.bar(Bar::TopBar),
        ["pill", "automatic", "search", "meter", "button", "button"]
    );
    assert_eq!(
        rig.bar(Bar::PaneHeader),
        ["user-host", "git", "host-badges", "host-note"]
    );
    // The footer and the status bar start empty (their items are there to be put in); the AI
    // agent's item is the only one there, and it shows nothing until the agent is active.
    assert!(rig.bar(Bar::PaneFooter).is_empty());
    assert_eq!(rig.bar(Bar::StatusBar), ["agent"]);
    let listed: Vec<_> = available(&rig.state.entries, &rig.state.layout, "")
        .iter()
        .map(|e| e.r.item.clone())
        .collect();
    assert_eq!(listed.len(), 6, "{listed:?}");
}

#[test]
fn a_drag_from_the_list_into_its_bar_puts_the_item_at_the_place() {
    let mut rig = Rig::new();
    let size = r("core", "pane-size");
    let out = rig.drag(&size, Some((Bar::PaneFooter, 0)));
    assert!(out.changed);
    assert_eq!(rig.bar(Bar::PaneFooter), ["pane-size"]);
    // Into the middle of the head bar.
    let out = rig.drag(&r("core", "host-note"), Some((Bar::PaneHeader, 4)));
    assert!(
        !out.changed,
        "it stands last in the header already: dropped on its own place"
    );
    // The list no longer offers it.
    assert!(!available(&rig.state.entries, &rig.state.layout, "")
        .iter()
        .any(|e| e.r == size));
    // What was dropped is stored for the next start.
    assert_eq!(rig.stored.layout.pane_footer, [size]);
}

#[test]
fn a_drop_on_a_bar_the_item_does_not_belong_to_is_refused() {
    let mut rig = Rig::new();
    let size = r("core", "pane-size");
    let out = rig.drag(&size, Some((Bar::StatusBar, 0)));
    assert!(!out.changed);
    assert_eq!(rig.bar(Bar::StatusBar), ["agent"]);
    assert!(rig.state.hover.is_none());
    // The keyboard says why when the bar is wrong: the item goes to its own bar.
    rig.state.sel = Some(Sel::Listed(size));
    assert!(rig.nav(Nav::Enter));
    assert_eq!(rig.bar(Bar::PaneFooter), ["pane-size"]);
}

#[test]
fn a_drag_within_a_bar_reorders_and_out_of_a_bar_removes() {
    let mut rig = Rig::new();
    let broadcast = r("broadcast", "button");
    // To the front: it was the last of six.
    assert!(rig.drag(&broadcast, Some((Bar::TopBar, 0))).changed);
    assert_eq!(rig.bar(Bar::TopBar)[0], "button");
    assert_eq!(rig.state.layout.top[0], broadcast);
    // Dropped where it stands: nothing.
    assert!(!rig.drag(&broadcast, Some((Bar::TopBar, 0))).changed);
    assert!(!rig.drag(&broadcast, Some((Bar::TopBar, 1))).changed);
    // To the end: the place after the last chip.
    assert!(rig.drag(&broadcast, Some((Bar::TopBar, 6))).changed);
    assert_eq!(rig.state.layout.top[5], broadcast);
    // Out of the bar: removed, and listed again.
    assert!(rig.drag(&broadcast, None).changed);
    assert!(!rig.state.layout.top.contains(&broadcast));
    assert!(rig.state.layout.removed.contains(&broadcast));
    assert!(available(&rig.state.entries, &rig.state.layout, "")
        .iter()
        .any(|e| e.r == broadcast));
    // Back in from the list.
    assert!(rig.drag(&broadcast, Some((Bar::TopBar, 2))).changed);
    assert_eq!(rig.state.layout.top[2], broadcast);
    assert!(!rig.state.layout.removed.contains(&broadcast));
}

#[test]
fn a_drag_of_the_list_that_lands_nowhere_changes_nothing() {
    let mut rig = Rig::new();
    let out = rig.drag(&r("core", "pane-size"), None);
    assert!(!out.changed);
    assert!(rig.stored.layout == BarLayout::default());
    // Escape while dragging only ends the drag.
    let _ = rig.update(Msg::Shell(ShellMsg::DragMove {
        payload: payload_of(&r("core", "pane-size")),
        pos: Point::ORIGIN,
    }));
    assert!(rig.state.drag.is_some());
    let _ = rig.update(Msg::Shell(ShellMsg::DragCancel));
    assert!(rig.state.drag.is_none() && rig.state.hover.is_none());
}

#[test]
fn every_drag_has_a_key() {
    let mut rig = Rig::new();
    // Tab picks the first chip, Right moves it one place, Left back.
    assert!(!rig.nav(Nav::Switch));
    assert_eq!(rig.state.sel, Some(Sel::Placed(r("tunnels", "pill"))));
    assert!(rig.nav(Nav::Right));
    assert_eq!(rig.bar(Bar::TopBar)[..2], ["automatic", "pill"]);
    assert!(rig.nav(Nav::Left));
    assert_eq!(rig.bar(Bar::TopBar)[0], "pill");
    // At the edge there is nothing to move.
    assert!(!rig.nav(Nav::Left));
    // Down walks the chips of all bars in order.
    for _ in 0..6 {
        let _ = rig.nav(Nav::Down);
    }
    assert_eq!(rig.state.sel, Some(Sel::Placed(r("core", "user-host"))));
    // Delete takes it out and picks it in the list; Enter puts it back at the end of its bar.
    assert!(rig.nav(Nav::Delete));
    assert_eq!(rig.state.sel, Some(Sel::Listed(r("core", "user-host"))));
    assert_eq!(
        rig.bar(Bar::PaneHeader),
        ["git", "host-badges", "host-note"]
    );
    assert!(rig.nav(Nav::Enter));
    assert_eq!(
        rig.bar(Bar::PaneHeader).last().map(String::as_str),
        Some("user-host")
    );
    assert_eq!(rig.state.sel, Some(Sel::Placed(r("core", "user-host"))));
    // Tab goes to the list, the arrows walk it, Enter puts the pick into its bar.
    let _ = rig.nav(Nav::Switch);
    let Some(Sel::Listed(first)) = rig.state.sel.clone() else {
        panic!("a pick in the list")
    };
    let _ = rig.nav(Nav::Down);
    assert_ne!(rig.state.sel, Some(Sel::Listed(first)));
    assert!(rig.nav(Nav::Enter));
}

#[test]
fn the_buttons_do_what_the_keys_do() {
    let mut rig = Rig::new();
    rig.state.sel = Some(Sel::Listed(r("core", "pane-size")));
    assert!(rig.update(Msg::Add).changed);
    assert_eq!(rig.bar(Bar::PaneFooter), ["pane-size"]);
    assert!(!rig.update(Msg::Move(1)).changed, "alone in its bar");
    assert!(rig.update(Msg::Remove).changed);
    assert!(rig.bar(Bar::PaneFooter).is_empty());
}

#[test]
fn reset_restores_the_defaults_of_the_modules() {
    let mut rig = Rig::new();
    let _ = rig.drag(&r("broadcast", "button"), None);
    let _ = rig.drag(&r("core", "pane-size"), Some((Bar::PaneFooter, 0)));
    let _ = rig.update(Msg::Place("plugin.x.view".into(), Place::Left));
    assert!(rig.update(Msg::Reset).changed);
    assert_eq!(rig.stored, Stored::default());
    assert_eq!(rig.bar(Bar::TopBar).len(), 6);
    assert!(rig.bar(Bar::PaneFooter).is_empty());
}

#[test]
fn the_list_is_searchable_and_grouped() {
    let mut rig = Rig::new();
    let mut texts = rig.state.entries.clone();
    for e in &mut texts {
        e.title = e.title.replace('-', " ");
    }
    rig.state.entries = texts;
    let found = |rig: &Rig, s: &str| -> Vec<String> {
        available(&rig.state.entries, &rig.state.layout, s)
            .iter()
            .map(|e| e.r.item.clone())
            .collect()
    };
    assert_eq!(found(&rig, "PANE"), ["pane-size"]);
    assert_eq!(
        found(&rig, " secrets "),
        ["state"],
        "by title or group, case aside"
    );
    assert!(found(&rig, "no such thing").is_empty());
    // Groups stand together, in the order of the rank.
    let mut rank_then_group = rig.state.entries.clone();
    rank_then_group[0].rank = 0;
    rank_then_group[0].group = "zzz".into();
    let list = available(&rank_then_group, &BarLayout::default(), "");
    assert_eq!(list[0].group, "zzz");
}

#[test]
fn items_of_a_module_that_is_off_leave_the_bars_and_the_list_and_come_back_in_place() {
    let on = Rig::new();
    assert!(on.state.layout.top.contains(&r("broadcast", "button")));
    // The user's order, saved while the module was on.
    let mut stored = Stored {
        layout: on.state.layout.clone(),
        ..Stored::default()
    };
    stored.layout.top.swap(0, 5);
    let off = active(&["broadcast"]);
    let drawn = resolved(&stored, &off);
    assert!(!drawn.top.contains(&r("broadcast", "button")));
    assert!(
        off.item(&r("broadcast", "button")).is_none(),
        "not in the list either"
    );
    assert!(off.item(&r("broadcast", "targets")).is_none());
    // An edit while it is off keeps its place in the stored layout …
    let mut rig = Rig::without(&["broadcast"]);
    rig.stored = stored.clone();
    rig.sync();
    let _ = rig.drag(&r("core", "pane-size"), Some((Bar::PaneFooter, 0)));
    assert!(rig.stored.layout.top.contains(&r("broadcast", "button")));
    // … so switching the module on again shows it again.
    let back = resolved(&rig.stored, &active(&[]));
    assert!(back.top.contains(&r("broadcast", "button")));
    assert_eq!(back.pane_footer, [r("core", "pane-size")]);
}

#[test]
fn the_file_round_trips_and_a_new_default_item_still_comes() {
    let mut rig = Rig::new();
    let _ = rig.drag(&r("broadcast", "button"), Some((Bar::TopBar, 0)));
    let _ = rig.drag(&r("core", "host-note"), None);
    let _ = rig.drag(&r("tunnels", "running"), Some((Bar::StatusBar, 0)));
    let _ = rig.update(Msg::Place("plugin.alarm.view".into(), Place::Left));
    let dir = TempDir::new();
    let path = dir.path().join(bars_store::FILE);
    bars_store::save(&path, &rig.stored).unwrap();
    let read = bars_store::load(&path);
    assert!(!read.unusable && read.dropped == 0);
    assert_eq!(read.stored, rig.stored);
    assert_eq!(
        resolved(&read.stored, &rig.active),
        rig.state.layout,
        "the same bars after a restart"
    );
}

fn app() -> crate::App {
    crate::test_env::app()
}

#[test]
fn the_command_opens_the_mode_and_escape_and_done_leave_it() {
    let mut app = app();
    assert!(app.w.customize.is_none());
    let _ = app.run_user_command("ui.customize");
    let state = app.w.customize.as_ref().expect("the mode is on");
    assert!(!state.entries.is_empty() && !state.modules.rows.is_empty());
    let _ = app.view();
    // Keys do not reach the shell: a letter changes nothing, Escape leaves.
    let key = |key: Key| crate::test_env::key_press(key, Modifiers::empty(), None);
    let _ = app.update(key(Key::Character("x".into())));
    assert!(app.w.customize.is_some());
    let _ = app.update(key(Key::Named(Named::Escape)));
    assert!(app.w.customize.is_none());
    let _ = app.run_user_command("ui.customize");
    let _ = app.update(crate::Message::Customize(Msg::Done));
    assert!(app.w.customize.is_none());
    // Presentation mode on: the mode still draws (its texts go through the masks).
    let _ = app.run_user_command("ui.customize");
    app.present.on = true;
    let _ = app.view();
}

#[test]
fn the_head_bar_draws_what_the_layout_says() {
    let mut app = app();
    let win = &app.w;
    let all = [
        titlebar::TopEntry::Tunnels,
        titlebar::TopEntry::Automatic,
        titlebar::TopEntry::Search,
        titlebar::TopEntry::Meter,
        titlebar::TopEntry::Presentation,
        titlebar::TopEntry::Broadcast,
    ];
    assert_eq!(app.top_entries(win), all, "as it always was");
    assert!(crate::titlebar::presentation_space(1400.0) > 0.0);
    // Take the presentation button out: no room for it either.
    let at = app.bars.stored.layout.resolve(&app.bars.active).layout;
    app.bars.stored.layout = at;
    let pos = app
        .bars
        .stored
        .layout
        .top
        .iter()
        .position(|r| r.owner.as_str() == "presentation")
        .unwrap();
    let gone = app.bars.stored.layout.remove(Bar::TopBar, pos).unwrap();
    app.bars_changed();
    assert_eq!(gone.owner.as_str(), "presentation");
    assert!(!app
        .top_entries(&app.w)
        .contains(&titlebar::TopEntry::Presentation));
    assert_eq!(crate::titlebar::presentation_space(1400.0), 0.0);
    let _ = app.view();
    // Its module off: the item is not offered and not drawn, whatever the layout says.
    let _ = app.switch_module("broadcast", false);
    assert!(!app
        .top_entries(&app.w)
        .contains(&titlebar::TopEntry::Broadcast));
    assert!(app.bars.active.item(&r("broadcast", "button")).is_none());
}

#[test]
fn the_mode_follows_a_module_that_is_switched_while_it_is_open() {
    let mut app = app();
    let _ = app.run_user_command("ui.customize");
    let has = |app: &crate::App, owner: &str| {
        app.w
            .customize
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .any(|e| e.r.owner.as_str() == owner)
    };
    assert!(has(&app, "broadcast"));
    let _ = app.update(crate::Message::Customize(Msg::Modules(
        crate::modules::page::Msg::Switch("broadcast".into(), false),
    )));
    assert!(!has(&app, "broadcast"));
    assert!(!app
        .w
        .customize
        .as_ref()
        .unwrap()
        .layout
        .top
        .iter()
        .any(|r| r.owner.as_str() == "broadcast"));
    let _ = app.update(crate::Message::Customize(Msg::Modules(
        crate::modules::page::Msg::Switch("broadcast".into(), true),
    )));
    assert!(has(&app, "broadcast"));
}

#[test]
fn a_change_is_saved_and_read_again_by_the_next_start() {
    let dir = TempDir::new();
    let mut app = crate::test_env::app_with_config(dir.path());
    let _ = app.run_user_command("ui.customize");
    let _ = app.update(crate::Message::Customize(Msg::Select(Sel::Listed(r(
        "core",
        "pane-size",
    )))));
    let _ = app.update(crate::Message::Customize(Msg::Add));
    let path = dir.path().join("patina").join(bars_store::FILE);
    assert!(path.exists(), "written beside the config file");
    let next = crate::test_env::app_with_config(dir.path());
    assert!(next
        .bars
        .stored
        .layout
        .pane_footer
        .contains(&r("core", "pane-size")));
    // A hostile file is moved aside and the defaults come back, with a notice.
    std::fs::write(&path, "version = 1\ntop = [\"a:b\", \n").unwrap();
    let broken = crate::test_env::app_with_config(dir.path());
    assert!(broken.bars.stored == Stored::default());
    assert!(path.with_file_name("bars.toml.broken").exists());
    assert!(!broken.bars.notices().is_empty());
}

#[test]
fn the_texts_are_there_in_german() {
    for key in [
        "Customise",
        "Available items",
        "Head bar",
        "Pane header",
        "Pane footer",
        "Status bar",
        "Reset",
        "Done",
        "drop here",
        "Take out",
        "Move left",
        "Move right",
        "Left",
        "Right",
        "Search …",
        "Modules",
        "Terminal",
        "Name",
        "Tabs",
        "Patina",
        "Customise the window",
    ] {
        assert!(i18n::tests::has_german(key), "{key}");
    }
    for def in [
        "Tunnels",
        "Search",
        "Automatic rules",
        "Host note",
        "CPU / RAM / network",
        "Pane size",
        "Broadcast targets",
    ] {
        assert!(i18n::tests::has_german(def), "{def}");
    }
    let mut app = app();
    i18n::set_language(Lang::De);
    assert_eq!(view::bar_name(Bar::StatusBar), "Statusleiste");
    let _ = app.run_user_command("ui.customize");
    let _ = app.view();
    let titles: Vec<_> = app
        .w
        .customize
        .as_ref()
        .unwrap()
        .entries
        .iter()
        .map(|e| e.title.clone())
        .collect();
    assert!(titles.iter().all(|t| !t.is_empty()));
    assert!(titles.contains(&"Pane-Größe".to_owned()), "{titles:?}");
    i18n::set_language(Lang::En);
}

use crate::titlebar;

#[test]
fn the_status_bar_and_the_footer_show_what_was_put_in() {
    let mut app = app();
    assert!(app.status_bar(&app.w).is_none(), "empty by default");
    app.bars.stored.layout = app.bars.stored.layout.resolve(&app.bars.active).layout;
    for (bar, owner, item) in [
        (Bar::StatusBar, "secrets", "state"),
        (Bar::PaneFooter, "core", "pane-size"),
    ] {
        let rf = r(owner, item);
        let end = app.bars.stored.layout.bar(bar).len();
        app.bars
            .stored
            .layout
            .insert(&app.bars.active, bar, rf, end)
            .unwrap();
    }
    app.bars_changed();
    assert!(app.status_bar(&app.w).is_some());
    assert!(app.bar_row(Bar::PaneFooter, &app.w, None, false).is_some());
    let _ = app.view();
    // Its module off: nothing is left to draw.
    let _ = app.switch_module("secrets", false);
    assert!(app.status_bar(&app.w).is_none());
}

// ---- offscreen pictures (`PATINA_SCREENS_DIR=<dir> cargo test --bin patina customize::tests::shots -- --ignored`) ----

/// Draws `element` offscreen (software renderer, no GPU) at `size` and `scale`: RGBA pixels.
pub(super) fn render<M>(
    mut element: iced::Element<'_, M>,
    size: iced::Size,
    scale: f32,
) -> Vec<u8> {
    use iced::advanced::layout::Limits;
    use iced::advanced::renderer::{Headless, Style};
    use iced::advanced::widget::Tree;
    use iced::advanced::Renderer as _;
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let mut fs = iced::advanced::graphics::text::font_system()
            .write()
            .unwrap();
        for bytes in crate::fonts::FONT_FILES {
            fs.load_font(std::borrow::Cow::Borrowed(bytes));
        }
    });
    let mut renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        crate::fonts::UI_FONT,
        iced::Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    let mut tree = Tree::new(&element);
    let node =
        element
            .as_widget_mut()
            .layout(&mut tree, &renderer, &Limits::new(iced::Size::ZERO, size));
    let bounds = iced::Rectangle::with_size(size);
    renderer.reset(bounds);
    let theme = iced::Theme::Dark;
    element.as_widget().draw(
        &tree,
        &mut renderer,
        &theme,
        &Style {
            text_color: theme.palette().text,
        },
        iced::advanced::layout::Layout::new(&node),
        iced::mouse::Cursor::Unavailable,
        &bounds,
    );
    renderer.screenshot(
        iced::Size::new((size.width * scale) as u32, (size.height * scale) as u32),
        scale,
        iced::Color::BLACK,
    )
}

fn picture(state: &State, size: iced::Size, scale: f32) -> Vec<u8> {
    render(
        view(Data {
            state,
            t: crate::tokens_iced::tokens(),
        }),
        size,
        scale,
    )
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn window_probe() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        return;
    };
    let app = app();
    let _ = app.view();
    let size = iced::Size::new(1440.0, 900.0);
    let pixels = render(app.view(), size, 1.0);
    let path = std::path::PathBuf::from(dir).join("probe.png");
    let file = std::fs::File::create(&path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 1440, 900);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
}

#[test]
#[ignore = "writes pictures to PATINA_SCREENS_DIR, to look at"]
fn shots() {
    let Some(dir) = std::env::var_os("PATINA_SCREENS_DIR") else {
        eprintln!("PATINA_SCREENS_DIR is not set: no pictures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |pixels: Vec<u8>, w: u32, h: u32, name: &str| {
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        let path = dir.join(format!("{name}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        eprintln!("wrote {}", path.display());
    };
    // Invented data as in the mockup: an alarm item of a plugin (red), a plugin card, one
    // module opened.
    let sample = |state: &mut State, lang: Lang| {
        let alarm = r("plugin.alarm-list", "pane-badge");
        state.entries.push(Entry {
            r: alarm.clone(),
            bar: Bar::PaneHeader,
            title: if lang == Lang::De {
                "Alarme für diesen Host"
            } else {
                "Alarms for this host"
            }
            .to_owned(),
            group: "Alarm list".to_owned(),
            rank: 2,
            tone: Some("red".to_owned()),
        });
        state.layout.pane_header.push(alarm);
        // Ten modules, as many as the mockup shows.
        state.modules.rows.truncate(10);
        state.plugins = vec![PluginCard {
            name: "Alarm list".to_owned(),
            api: 7,
            kind: "WASM".to_owned(),
            points: vec![
                "Sidebar",
                "Own pane type",
                "Pane header",
                "Head bar",
                "Hover card",
                "Pane menu",
            ],
        }];
    };
    for (lang, name) in [(Lang::De, "customize-de"), (Lang::En, "customize-en")] {
        let mut app = app();
        i18n::set_language(lang);
        let _ = app.run_user_command("ui.customize");
        sample(app.w.customize.as_mut().unwrap(), lang);
        // A pick in the list, and a drag over the pane header with its drop place.
        let note = r("core", "pane-size");
        {
            let state = app.w.customize.as_mut().unwrap();
            state.sel = Some(Sel::Listed(note.clone()));
        }
        let state = app.w.customize.as_ref().unwrap();
        let size = iced::Size::new(1440.0, 900.0);
        write(picture(state, size, 2.0), 2880, 1800, name);
        // While dragging: the chip follows the pointer, the bar shows where it lands.
        let mut app = crate::test_env::app();
        i18n::set_language(lang);
        let _ = app.run_user_command("ui.customize");
        let state = app.w.customize.as_mut().unwrap();
        sample(state, lang);
        state.drag = Some((r("core", "host-note"), Point::new(820.0, 300.0)));
        state.hover = Some((Bar::PaneHeader, 1));
        let state = app.w.customize.as_ref().unwrap();
        write(
            picture(state, size, 2.0),
            2880,
            1800,
            &format!("{name}-drag"),
        );
        // One module opened: the long text and what it adds are behind the arrow.
        let mut app = crate::test_env::app();
        i18n::set_language(lang);
        let _ = app.run_user_command("ui.customize");
        let state = app.w.customize.as_mut().unwrap();
        sample(state, lang);
        state.expanded.insert("ai".to_owned());
        let state = app.w.customize.as_ref().unwrap();
        write(
            picture(state, size, 2.0),
            2880,
            1800,
            &format!("{name}-details"),
        );
    }
}

#[test]
fn a_place_is_kept_per_view_within_the_limit_and_a_built_in_panel_takes_only_an_edge() {
    let mut rig = Rig::new();
    assert!(
        rig.update(Msg::Place("plugin.x.v".into(), Place::Pane))
            .changed
    );
    assert!(
        !rig.update(Msg::Place("plugin.x.v".into(), Place::Pane))
            .changed,
        "the same place again changes nothing"
    );
    assert!(
        rig.update(Msg::Place("plugin.x.v".into(), Place::Tab))
            .changed
    );
    assert_eq!(rig.stored.docks["plugin.x.v"], Place::Tab);
    // A built-in panel is a sidebar: the edges only.
    assert!(
        !rig.update(Msg::Place("hosts.cockpit".into(), Place::Pane))
            .changed
    );
    assert!(
        !rig.update(Msg::Place("hosts.cockpit".into(), Place::Tab))
            .changed
    );
    assert!(
        rig.update(Msg::Place("hosts.cockpit".into(), Place::Left))
            .changed
    );
    // The file holds so many views; a view that is in already may still change its place.
    for n in rig.stored.docks.len()..bars_store::MAX_DOCKS {
        let _ = rig.update(Msg::Place(format!("plugin.y.v{n}"), Place::Left));
    }
    assert_eq!(rig.stored.docks.len(), bars_store::MAX_DOCKS);
    assert!(
        !rig.update(Msg::Place("plugin.z.v".into(), Place::Left))
            .changed
    );
    assert!(
        rig.update(Msg::Place("plugin.x.v".into(), Place::Right))
            .changed
    );
    assert!(!rig.stored.docks.contains_key("plugin.z.v"));
}

#[test]
fn the_pane_menu_has_an_entry_that_opens_the_mode() {
    let mut app = app();
    let pane = app.focused().id;
    let _ = app.update(crate::Message::View(
        pane,
        crate::view::ViewEvent::ContextMenu {
            position: Point::new(10.0, 20.0),
            block: None,
        },
    ));
    let state = app.w.menu.take().expect("the menu opens");
    assert!(state.module_entries >= 1);
    let at = app
        .w
        .menu_modules
        .iter()
        .position(|e| e.command.as_str() == "ui.customize")
        .expect("the entry");
    assert_eq!(app.w.menu_modules[at].label, "Customise the window");
    assert!(app.w.customize.is_none());
    let _ = app.run_module_menu(at as u8);
    assert!(app.w.customize.is_some(), "it opens the mode");
}

#[test]
fn the_chips_carry_the_role_of_their_item_and_the_modules_a_short_text() {
    let mut app = app();
    let _ = app.run_user_command("ui.customize");
    let state = app.w.customize.as_ref().expect("the mode is on");
    let tone = |owner: &str, item: &str| {
        state
            .entries
            .iter()
            .find(|e| e.r.owner.as_str() == owner && e.r.item == item)
            .unwrap_or_else(|| panic!("{owner}:{item}"))
            .tone
            .clone()
    };
    assert_eq!(tone("core", "host-badges").as_deref(), Some("orange"));
    assert_eq!(tone("core", "pane-size"), None);
    for e in &state.entries {
        if let Some(t) = &e.tone {
            assert!(TONES.contains(&t.as_str()), "{t} is a token role");
        }
    }
    // One line each; the long text is behind the chevron.
    for row in &state.modules.rows {
        let short = row.short[0].as_str();
        assert!(!short.is_empty() && !short.contains('\n'), "{}", row.id);
        assert!(
            short.len() <= row.summary[0].len(),
            "{}: shorter than the summary",
            row.id
        );
    }
}

/// The pixels of `app`'s window in the accent colour (`Done` is the only accent fill in the
/// header strip) within the top `strip` rows.
fn accent_pixels(app: &crate::App, size: iced::Size, strip: usize) -> usize {
    let c = crate::tokens_iced::color(crate::tokens_iced::tokens().color.accent);
    let want = [c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32);
    let pixels = crate::shots::raster(app, size);
    let width = size.width as usize;
    pixels[..strip * width * 4]
        .chunks_exact(4)
        .filter(|p| (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 2))
        .count()
}

#[test]
fn the_done_button_stays_in_the_window_at_every_window_size() {
    for lang in [Lang::En, Lang::De] {
        for (w, h) in [
            (640.0, 360.0),
            (760.0, 480.0),
            (900.0, 600.0),
            (1440.0, 900.0),
        ] {
            let mut app = crate::test_env::app();
            i18n::set_language(lang);
            app.w.window_width = w;
            app.w.window_height = h;
            let _ = app.customize_open();
            let size = iced::Size::new(w, h);
            // The button is some 60 x 24 px: found only when it is inside the window.
            assert!(
                accent_pixels(&app, size, 44) > 500,
                "{lang:?} {w}x{h}: no Done button in the header"
            );
        }
    }
}

#[test]
fn an_item_that_fits_two_bars_is_one_row_and_lands_in_the_bar_it_is_dropped_on() {
    let mut rig = Rig::new();
    // The rig titles items by their ids; the window gives both clocks one title.
    for e in rig
        .state
        .entries
        .iter_mut()
        .filter(|e| e.r.item.starts_with("clock"))
    {
        e.title = "Clock".to_owned();
    }
    let rows = |rig: &Rig| -> Vec<String> {
        available(&rig.state.entries, &rig.state.layout, "")
            .iter()
            .filter(|e| e.title == "Clock")
            .map(|e| e.r.item.clone())
            .collect()
    };
    assert_eq!(
        rows(&rig).len(),
        1,
        "the head bar's and the status bar's clock are one row"
    );
    let clock = r("core", "clock");
    assert_eq!(rig.state.family_bars(&clock), [Bar::TopBar, Bar::StatusBar]);
    // Dropped on the status bar: the item of that bar is placed, not the row's first one.
    assert!(rig.drag(&clock, Some((Bar::StatusBar, 0))).changed);
    assert_eq!(rig.bar(Bar::StatusBar), ["clock-status", "agent"]);
    assert!(!rig.bar(Bar::TopBar).contains(&"clock".to_owned()));
    // What is left of the row is the other bar's item.
    assert_eq!(rows(&rig), ["clock"]);
    assert_eq!(rig.state.family_bars(&clock), [Bar::TopBar]);
    // A bar it does not fit still refuses it.
    assert!(!rig.drag(&clock, Some((Bar::PaneFooter, 0))).changed);
    assert!(rig.drag(&clock, Some((Bar::TopBar, 0))).changed);
    assert!(rows(&rig).is_empty());
}
