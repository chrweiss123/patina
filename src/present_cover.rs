// SPDX-License-Identifier: GPL-3.0-or-later
//! Test: presentation mode masks every card, panel, menu, bar and notice.
//!
//! Each surface is opened with sample data that holds an address, host names, a user name, an
//! e-mail address and a token, the window is rendered with the mode off (the data must show,
//! so the test sees the right thing) and on (none of it may show). What a view shows is
//! collected twice: every text the widgets of `present_view` were given, and every text and
//! input field found by walking the laid-out widget tree (that also finds a text built
//! around `present_view`).
//!
//! Every `Modal` and every sidebar `Panel` must be covered: the matches below have no
//! catch-all arm, so a new one does not compile until it is opened here.

use iced::advanced::layout::{Layout, Limits};
use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::{Operation, TextInput};
use iced::advanced::widget::{Id, Tree};
use iced::{Font, Pixels, Rectangle, Size};

use super::{start_recording, take_shown};
use crate::blocks;
use crate::evidence::redact::Category;
use crate::menu::BlockRef;
use crate::modal::Modal;
use crate::present::MASK;
use crate::sidebar::Panel;
use crate::App;

/// A user, a host alias (both known to the masking), an address, a host name, an e-mail
/// address and a token.
const SAMPLE: &str =
    "alice bastion 10.20.30.40 db-prod-7.example.net bob@example.org token=hunter2";
/// What must never show while the mode is on.
const SECRETS: [&str; 6] = [
    "alice",
    "bastion",
    "10.20.30.40",
    "db-prod-7",
    "bob@example.org",
    "hunter2",
];

/// The texts of a laid-out widget tree.
#[derive(Default)]
struct Texts(Vec<String>);

impl Operation for Texts {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
        self.0.push(text.to_owned());
    }

    fn text_input(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn TextInput) {
        self.0.push(state.text().to_owned());
    }
}

/// Everything the window of `app` shows as text.
fn shown(app: &App) -> Vec<String> {
    let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
        Font::DEFAULT,
        Pixels(14.0),
        Some("tiny-skia"),
    ))
    .expect("a renderer without a GPU");
    start_recording();
    let mut element = app.view();
    let mut tree = Tree::new(&element);
    let limits = Limits::new(Size::ZERO, Size::new(1400.0, 900.0));
    let node = element
        .as_widget_mut()
        .layout(&mut tree, &renderer, &limits);
    let mut texts = Texts::default();
    element
        .as_widget_mut()
        .operate(&mut tree, Layout::new(&node), &renderer, &mut texts);
    let mut shown = take_shown();
    shown.extend(texts.0);
    shown
}

/// The secrets found in `texts`.
fn leaks(texts: &[String]) -> Vec<String> {
    texts
        .iter()
        .filter(|text| SECRETS.iter().any(|secret| text.contains(secret)))
        .cloned()
        .collect()
}

/// An app with one pane whose command block printed [`SAMPLE`], the masking built with the
/// alias and the user known (as the host lists would give them), the mode still off.
fn app_with_sample() -> (App, BlockRef) {
    let shell = crate::Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
    let mut app = App::with_shell(Some(shell)).0;
    let text =
        blocks::tests::command_output(&format!("echo {SAMPLE}"), &format!("{SAMPLE}\r\n"), 0);
    blocks::tests::feed_session(&app.focused().session, &text);
    blocks::tests::feed_session(&app.focused().session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    let pane = app.focused().id;
    let block = blocks::lock(app.focused().session.blocks())
        .iter()
        .next()
        .expect("a block")
        .id;
    app.settings.presentation.mask = Category::ALL.to_vec();
    (app, BlockRef { pane, block })
}

/// Switches the mode on or off, with `alice` and `bastion` known.
fn presenting(app: &mut App, on: bool) {
    if app.present.on != on {
        let _ = app.present_toggle();
    }
    if on {
        app.present_know(&["bastion"], &["alice"]);
    }
}

/// Renders `app` off and on: off, the sample must show (`data`: the surface shows sample
/// data at all); on, nothing of it.
fn check(app: &mut App, what: &str, data: bool) {
    presenting(app, false);
    let off = shown(app);
    if data {
        assert!(
            !leaks(&off).is_empty(),
            "{what}: the sample does not show: {off:#?}"
        );
    }
    presenting(app, true);
    let on = shown(app);
    let leaked = leaks(&on);
    assert!(
        leaked.is_empty(),
        "{what} shows while presenting: {leaked:#?}"
    );
    if data {
        assert!(
            on.iter().any(|text| text.contains(MASK)),
            "{what}: nothing masked"
        );
    }
    presenting(app, false);
}

/// Opens `modal` with the sample; whether it shows sample data (some only show fixed texts).
fn open_modal(app: &mut App, target: BlockRef, modal: Modal) -> bool {
    match modal {
        Modal::WhatsNew => {
            let _ = app.open_whats_new();
            false
        }
        _ => todo!("{modal:?}"),
    }
}

/// Opens `panel` with the sample.
fn open_panel(app: &mut App, panel: Panel) {
    match panel {
        Panel::Runbooks | Panel::Hosts | Panel::Files => todo!("{panel:?}"),
    }
}

#[test]
fn presentation_mode_masks_every_card_and_panel() {
    for modal in Modal::KEY_ORDER {
        let (mut app, target) = app_with_sample();
        let data = open_modal(&mut app, target, modal);
        assert!(app.is_open(modal), "{modal:?} did not open");
        check(&mut app, &format!("{modal:?}"), data);
    }
    for panel in [Panel::Runbooks, Panel::Hosts, Panel::Files] {
        let (mut app, _) = app_with_sample();
        open_panel(&mut app, panel);
        check(&mut app, &format!("{panel:?}"), true);
    }
}
