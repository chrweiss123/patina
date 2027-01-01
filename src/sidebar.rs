// SPDX-License-Identifier: GPL-3.0-or-later
//! The sidebar: a slot at the right edge of the window, beside the panes, that shows one
//! panel at a time (the runbooks first; a file browser or a host cockpit can follow).
//!
//! A panel is one variant of [`Panel`] plus one arm in each of the three dispatchers of
//! [`App`] here: what it draws inside the frame, what it does with a key while the sidebar
//! has the keyboard, and its messages. The slot itself owns what all panels share: which one
//! is open, whether the sidebar has the keyboard, the frame (title, close button, a key hint
//! at the bottom) and its width.
//!
//! The keyboard: the shortcut or palette entry of a panel opens it with the keyboard in the
//! sidebar (a second press closes it); Escape gives the keyboard back to the terminal
//! (the panel stays open), a click into a pane does too, a click into the sidebar takes it
//! again. While the sidebar has the keyboard no key reaches a shell; shortcuts still work.

use crate::present_view::text;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{button, column, container, mouse_area, row};
use iced::{Background, Border, Element, Length, Padding, Task};

use crate::bars_store::Side;
use crate::i18n::tr;
use crate::icons::{self, Glyph};
use crate::keymap::Action;
use crate::overlay;
use crate::shell::grip::GripEvent;
use crate::theme::{self, dim, ButtonKind};
use crate::{App, Message, Win};

/// Width of the sidebar (unscaled pixels). Plugin sidebars can be wider or narrower (see
/// `App::sidebar_width`).
pub(crate) const WIDTH: f32 = 340.0;

/// What the sidebar can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// The runbooks (see `runbooks_app.rs`).
    Runbooks,
    /// The host cockpit (see `cockpit_app.rs`).
    Hosts,
    /// The file browser (see `modules/files/app.rs`).
    Files,
    /// The AI assistant (see `ai/chat_app.rs`).
    Ai,
    /// The AI agent (see `ai/agent/app.rs`).
    Agent,
    /// The semantic search (see `semsearch_app.rs`).
    Search,
    /// A plugin's sidebar (see `plugin_app/view.rs`; which one is in `Win::plugin_panel`).
    Plugin,
    /// Remote access: shares, watched panes, connections and the emergency stop (see
    /// `modules/relay/share/app.rs`).
    Remote,
}

/// The slot of one window: up to two panels, one in each dock.
#[derive(Debug, Default)]
pub struct Slot {
    /// The active panel (the one that has or last had the keyboard), `None` while no sidebar is
    /// open.
    pub open: Option<Panel>,
    /// The active panel has the keyboard (see the module docs).
    pub focused: bool,
    /// The panel of the other dock while two docks are open at once.
    pub back: Option<Panel>,
}

impl Slot {
    /// Whether `panel` is shown, in either dock.
    pub fn shows(&self, panel: Panel) -> bool {
        self.open == Some(panel) || self.back == Some(panel)
    }

    /// Takes `panel` out. The panel of the other dock becomes the active one.
    pub fn close(&mut self, panel: Panel) {
        if self.open == Some(panel) {
            self.open = self.back.take();
            self.focused = false;
        } else if self.back == Some(panel) {
            self.back = None;
        }
    }

    /// Makes a shown `panel` the active one.
    pub fn activate(&mut self, panel: Panel) {
        if self.back == Some(panel) {
            self.back = self.open.replace(panel);
        }
    }

    /// Shows `panel` in the dock `side` and makes it the active one. A panel that stands in that
    /// dock already goes; the panel of the other dock stays. `open_side` is the dock of the
    /// active panel now.
    pub fn place(&mut self, panel: Panel, side: Side, open_side: Option<Side>) {
        if self.shows(panel) {
            return self.activate(panel);
        }
        if self.open.is_some() && open_side != Some(side) {
            self.back = self.open;
        }
        self.open = Some(panel);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The close button of the active panel.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "a route of tests that need a message to hand over"
        )
    )]
    Close,
    /// The close button of this panel's frame.
    ClosePanel(Panel),
    /// A click into the frame of this panel: it becomes the active one and takes the keyboard.
    FocusPanel(Panel),
    /// A message of the runbooks panel.
    Runbooks(crate::runbooks_app::Msg),
    /// A message of the host cockpit.
    Hosts(crate::cockpit_app::Msg),
    /// A message of the file browser.
    Files(crate::modules::files::app::Msg),
    /// A message of the AI assistant (also its answers for the settings page).
    Ai(crate::modules::ai::chat_app::Msg),
    /// A message of the AI agent.
    Agent(crate::modules::ai::agent::app::Msg),
    /// A message of the semantic search (also the answers of its work).
    Search(crate::semsearch_app::Msg),
    /// A tab of the dock: show the view with this id (`customize::docks`).
    Show(String),
    /// The handle of the dock at this edge moved by so many pixels (scaled, rounded).
    Resize(crate::bars_store::Side, i32),
    /// A double click on the handle: the dock gets its usual width again.
    ResetWidth(crate::bars_store::Side),
    /// The handle was let go: keep the width.
    Resized,
}

/// What a panel draws: the title, buttons beside it, its content and the key hint at the
/// bottom.
pub struct Content<'a> {
    pub title: String,
    pub buttons: Vec<Element<'a, Message>>,
    pub body: Element<'a, Message>,
    pub hint: String,
}

/// A small icon button for the title row of a panel, with its tooltip text as label.
pub fn header_button<'a>(glyph: Glyph, label: &'a str, on_press: Message) -> Element<'a, Message> {
    let t = theme::tokens();
    let size = dim::scaled(26.0);
    let icon = container(icons::icon(glyph, t.text_icon, dim::scaled(22.0))).center(Length::Fill);
    crate::tip::tip(
        button(icon)
            .padding(0)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .on_press(on_press)
            .style(theme::button_style_with_radius(
                ButtonKind::Ghost,
                dim::radius_button(),
            )),
        label,
        iced::widget::tooltip::Position::Bottom,
    )
}

/// The frame around a panel's content: the title row with the panel's buttons and the close
/// button, the content, the key hint. A border in the focus colour shows that the sidebar has
/// the keyboard. `width` is unscaled; the `handle` stands on the inner edge of the dock (drag it
/// to change the width); `tabs` (several views in the dock) stand above the title row.
fn frame<'a>(
    content: Content<'a>,
    focused: bool,
    width: f32,
    tabs: Option<Element<'a, Message>>,
    handle: Element<'a, Message>,
    side: Side,
    panel: Panel,
) -> Element<'a, Message> {
    let mut title_row = row![text(content.title)
        .size(dim::font_ui())
        .font(crate::fonts::UI_SEMIBOLD)
        .wrapping(text::Wrapping::None)
        .width(Length::Fill)]
    .spacing(dim::space_xs())
    .align_y(iced::Alignment::Center);
    for button in content.buttons {
        title_row = title_row.push(button);
    }
    title_row = title_row.push(header_button(
        Glyph::Close,
        tr("Close sidebar"),
        Message::Sidebar(Msg::ClosePanel(panel)),
    ));
    let mut body = column![].spacing(dim::space_s());
    if let Some(tabs) = tabs {
        body = body.push(tabs);
    }
    let body = body
        .push(title_row)
        .push(overlay::divider())
        // Clipped: a body taller than its room never draws over the hint below it.
        .push(container(content.body).height(Length::Fill).clip(true))
        .push(overlay::hint(content.hint));
    let framed = container(body)
        .padding(dim::space_l())
        .width(Length::Fixed(dim::scaled(width)))
        .height(Length::Fill)
        .style(move |_| {
            let t = theme::tokens();
            container::Style {
                background: Some(Background::Color(t.card)),
                text_color: Some(t.text),
                border: Border {
                    color: if focused { t.focus_ring } else { t.line },
                    width: if focused { 2.0 } else { 1.0 },
                    radius: dim::radius_card().into(),
                },
                ..container::Style::default()
            }
        });
    // Beside the panes with the same gap to the window edge as they have.
    let gap = theme::dim::pane_gap();
    let framed: Element<'a, Message> = match side {
        // The handle sits on the edge towards the panes.
        Side::Right => row![handle, framed].into(),
        Side::Left => row![framed, handle].into(),
    };
    let framed = container(framed).padding(Padding {
        top: 0.0,
        right: gap,
        bottom: gap,
        left: 0.0,
    });
    mouse_area(framed)
        .on_press(Message::Sidebar(Msg::FocusPanel(panel)))
        .into()
}

impl App {
    /// The panel of `win` that stands in the dock `side`, if one is open there. When a move in
    /// customise mode put both on one side, only the active one shows.
    pub(crate) fn dock_panel(&self, win: &Win, side: Side) -> Option<Panel> {
        [win.sidebar.open, win.sidebar.back]
            .into_iter()
            .flatten()
            .find(|p| self.panel_side(win, *p) == side)
    }

    /// The sidebar of `win` at the edge `side`, if a panel is open there.
    pub(crate) fn sidebar_view<'a>(
        &'a self,
        win: &'a Win,
        side: Side,
    ) -> Option<Element<'a, Message>> {
        let panel = self.dock_panel(win, side)?;
        let content = match panel {
            Panel::Runbooks => self.runbooks_panel(win),
            Panel::Hosts => self.cockpit_panel(win),
            Panel::Files => self.files_panel(win),
            Panel::Ai => self.ai_panel(win),
            Panel::Agent => self.agent_panel(win),
            Panel::Search => self.search_panel(win),
            Panel::Plugin => self.plugin_panel_view(win),
            Panel::Remote => self.share_panel(win),
        };
        let tokens = crate::tokens_iced::tokens();
        let handle = crate::shell::grip::grip(
            patina_layout::Axis::Vertical,
            dim::scaled(6.0),
            None,
            crate::shell::style::color(tokens.color.border_strong),
            crate::shell::style::color(tokens.color.accent),
            move |event| match event {
                GripEvent::Drag(delta) => {
                    Some(Message::Sidebar(Msg::Resize(side, delta.round() as i32)))
                }
                GripEvent::Double => Some(Message::Sidebar(Msg::ResetWidth(side))),
                GripEvent::End => Some(Message::Sidebar(Msg::Resized)),
                _ => None,
            },
        );
        Some(frame(
            content,
            win.sidebar.focused && win.sidebar.open == Some(panel),
            self.dock_width(win, side),
            self.dock_tabs_at(win, side),
            handle.into(),
            side,
            panel,
        ))
    }

    /// Opens `panel` with the keyboard in the sidebar, or closes it if it is open.
    pub(crate) fn toggle_sidebar(&mut self, panel: Panel) -> Task<Message> {
        if self.w.sidebar.shows(panel) {
            self.w.sidebar.close(panel);
            return Task::none();
        }
        self.focus_sidebar(panel);
        match panel {
            Panel::Runbooks => self.runbooks_opened(),
            Panel::Hosts => return self.cockpit_opened(),
            Panel::Files => self.files_opened(),
            Panel::Ai => return self.ai_opened(),
            Panel::Agent => return self.agent_opened(),
            Panel::Search => return self.search_opened(),
            Panel::Plugin => return self.plugin_panel_opened(),
            Panel::Remote => {}
        }
        crate::focus::release_text()
    }

    /// Closes the active panel; the panel of the other dock, if any, stays.
    pub(crate) fn close_sidebar(&mut self) {
        if let Some(panel) = self.w.sidebar.open {
            self.w.sidebar.close(panel);
        }
    }

    /// Shows `panel` in its dock without the keyboard (it replaces the panel of that dock).
    pub(crate) fn show_sidebar(&mut self, panel: Panel) {
        let side = self.panel_side(&self.w, panel);
        let open_side = self.w.sidebar.open.map(|_| self.sidebar_side(&self.w));
        self.w.sidebar.place(panel, side, open_side);
    }

    /// Shows `panel` with the keyboard in the sidebar.
    pub(crate) fn focus_sidebar(&mut self, panel: Panel) {
        self.show_sidebar(panel);
        self.w.sidebar.focused = true;
        // The keys leave any text field (the input line, a search bar keeps its text).
        self.w.input_line_focused = false;
    }

    pub(crate) fn sidebar_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::Close => self.close_sidebar(),
            Msg::ClosePanel(panel) => self.w.sidebar.close(panel),
            Msg::FocusPanel(panel) => {
                if self.w.sidebar.shows(panel) {
                    self.w.sidebar.activate(panel);
                    self.w.sidebar.focused = true;
                    self.w.input_line_focused = false;
                }
            }
            Msg::Runbooks(message) => return self.runbooks_message(message),
            Msg::Hosts(message) => return self.cockpit_message(message),
            Msg::Files(message) => return self.files_message(message),
            Msg::Ai(message) => return self.ai_message(message),
            Msg::Agent(message) => return self.agent_message(message),
            Msg::Search(message) => return self.search_message(message),
            Msg::Show(view) => return self.dock_show(&view),
            Msg::Resize(side, delta) => {
                let current = self.dock_width(&self.w, side);
                let width = crate::customize::docks::width_after(
                    current,
                    delta as f32 / dim::scaled(1.0),
                    side,
                );
                self.dock_set_width(side, Some(width));
            }
            Msg::ResetWidth(side) => {
                self.dock_set_width(side, None);
                self.bars_changed();
            }
            Msg::Resized => self.bars_changed(),
        }
        Task::none()
    }

    /// A key while the sidebar has the keyboard: the panel's keys, Escape gives the keyboard
    /// back to the terminal. Shortcuts pass (`None`); every other key ends here, so nothing
    /// typed for the sidebar reaches a shell.
    pub(crate) fn sidebar_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Task<Message>> {
        let panel = self.w.sidebar.open.filter(|_| self.w.sidebar.focused)?;
        let handled = match panel {
            Panel::Runbooks => self.runbooks_key(key, modifiers),
            Panel::Hosts => self.cockpit_key(key, modifiers),
            Panel::Files => self.files_key(key, modifiers),
            Panel::Ai => self.ai_key(key, modifiers),
            Panel::Agent => self.agent_key(key, modifiers),
            Panel::Search => self.semsearch_key(key, modifiers),
            Panel::Plugin => None,
            Panel::Remote => None,
        };
        if let Some(task) = handled {
            return Some(task);
        }
        if matches!(key, Key::Named(Named::Escape)) {
            self.w.sidebar.focused = false;
            return Some(Task::none());
        }
        if let Some(action) = self
            .key_action(key, modifiers, text)
            .filter(|action| self.shortcut_applies(*action))
        {
            // A key that types into a terminal (the word keys) has nothing to type into here.
            return action.shell_bytes().map(|_| Task::none());
        }
        // The shortcut of a command a module brought (Ctrl+Shift+Alt+F shows or hides the files):
        // not a typed action, but a shortcut all the same. A plugin's shortcut does not pass.
        if self
            .key_command(key, modifiers, text)
            .is_some_and(|(id, _)| {
                !id.as_str().starts_with(crate::keymap::PLUGIN_PREFIX)
                    && Action::from_id(id.as_str()).is_none()
            })
        {
            return None;
        }
        Some(Task::none())
    }
}
