// SPDX-License-Identifier: GPL-3.0-or-later
//! Keyboard focus for dialogs and overlays.
//!
//! iced focuses only text fields; buttons, switches and the like cannot be reached
//! with the keyboard. This module adds an application-level focus: while an overlay
//! is built, each control that can take the focus registers a [`Slot`] (in visual
//! order) and is wrapped in a ring that is drawn on the focused one. The overlay
//! keeps a [`Ring`] (which slot is focused), feeds it the keys and acts on the
//! returned [`Effect`].
//!
//! * The pure part: [`Slot`], [`Ring`], [`Ring::key`] (Tab, Shift+Tab, arrows, Enter,
//!   Space) and [`next_stop`] / [`group_step`]; no widgets involved.
//! * The build part: [`scoped`] collects the slots of one overlay while its view is built,
//!   [`control`] / [`register`] register a control, [`ring`] draws the ring. Outside
//!   [`scoped`] they do nothing (the same builders serve views without focus handling).
//! * The activation part: the message a control sends when activated is stored with the
//!   slot ([`Spec`]) and read back with [`press`] / [`adjust`], so the key handler needs
//!   no knowledge of the controls.
//!
//! Text fields stay iced's: the slot only remembers their widget id, and moving the
//! focus to or from one is done with [`move_task`].

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::container;
use iced::widget::Id;
use iced::{Background, Border, Element, Task};

use crate::theme::{self, dim};

/// What a control does when it has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Button, switch, list row: Enter and Space press it.
    Press,
    /// One of a group of exclusive choices (segmented control, scheme card, category
    /// list): the arrow keys move within the group and choose; Enter and Space press.
    Radio,
    /// A row of a list: Up and Down move within the group; Enter and Space press.
    List,
    /// A value with "less" and "more" (stepper, font choice): Left/Down and Right/Up.
    Adjust,
    /// An iced text field or editor; the keys belong to it.
    Text,
}

/// One control that can take the focus.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub kind: Kind,
    /// A disabled control is skipped.
    pub enabled: bool,
    /// Whether Tab stops here (a group of radio buttons has one stop: the chosen one).
    pub tab_stop: bool,
    /// Controls that belong together (consecutive slots with the same non-zero group).
    pub group: u32,
    /// The iced id of a text field or editor.
    pub text: Option<Id>,
}

impl Slot {
    pub fn press() -> Self {
        Self {
            kind: Kind::Press,
            enabled: true,
            tab_stop: true,
            group: 0,
            text: None,
        }
    }
}

/// The slot after (or before) `from` that Tab stops at; wraps. `from == None` starts at
/// the first (or last) stop. `None` if there is no stop at all.
pub fn next_stop(slots: &[Slot], from: Option<usize>, forward: bool) -> Option<usize> {
    let count = slots.len();
    if count == 0 {
        return None;
    }
    let start = match (from, forward) {
        (Some(from), _) => from.min(count - 1),
        (None, true) => count - 1,
        (None, false) => 0,
    };
    (1..=count)
        .map(|step| {
            if forward {
                (start + step) % count
            } else {
                (start + count - step % count) % count
            }
        })
        .find(|&index| slots[index].tab_stop && slots[index].enabled)
}

/// The enabled slot of the same group one step away from `from` (wraps within the group).
pub fn group_step(slots: &[Slot], from: usize, delta: isize) -> Option<usize> {
    let group = slots.get(from)?.group;
    if group == 0 {
        return None;
    }
    let members: Vec<usize> = (0..slots.len())
        .filter(|&i| slots[i].group == group && slots[i].enabled)
        .collect();
    let position = members.iter().position(|&i| i == from)?;
    let count = members.len() as isize;
    let target = (position as isize + delta).rem_euclid(count) as usize;
    (members[target] != from).then_some(members[target])
}

/// What a key press did to the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The key means nothing to the focus (the overlay may use it otherwise).
    Ignored,
    /// The focus moved to the current slot.
    Moved,
    /// The focused control is activated.
    Press(usize),
    /// The focus moved within a group; the control it moved to is chosen.
    Choose(usize),
    /// The value of the focused control changes by one step (-1 or +1).
    Adjust(usize, i32),
}

/// Which slot has the focus, and whether the ring is shown (it is only after a key press).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ring {
    current: Option<usize>,
    visible: bool,
    /// The focus sits in a text field or editor that was entered with Tab.
    in_text: bool,
}

impl Ring {
    /// A ring that starts at slot `index` without showing it yet.
    pub fn starting_at(index: usize) -> Self {
        Self {
            current: Some(index),
            visible: false,
            in_text: false,
        }
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// The slot to draw the ring on.
    pub fn shown(&self) -> Option<usize> {
        self.visible.then_some(self.current).flatten()
    }

    /// Back to "nothing focused" (a page was left).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Focuses `index` and shows the ring.
    pub fn set(&mut self, index: usize, slots: &[Slot]) {
        self.current = Some(index);
        self.visible = true;
        self.in_text = slots.get(index).is_some_and(|slot| slot.kind == Kind::Text);
    }

    /// True while the focus is in a text field that Tab moved into.
    pub fn in_text(&self) -> bool {
        self.in_text
    }

    /// The focus is in a text field that is no slot of the ring (one without an id).
    pub fn enter_text(&mut self) {
        self.in_text = true;
    }

    /// The text field gave up the focus (Escape).
    pub fn leave_text(&mut self) {
        self.in_text = false;
    }

    /// Feeds a key press. The slots are those of the last view.
    pub fn key(&mut self, key: &Key, modifiers: Modifiers, slots: &[Slot]) -> Effect {
        // The page got shorter: start again.
        if self.current.is_some_and(|current| current >= slots.len()) {
            self.current = None;
        }
        let current = self.current;
        let plain = !modifiers.control() && !modifiers.alt() && !modifiers.logo();
        let slot = current.map(|index| &slots[index]);
        match key {
            Key::Named(Named::Tab) if plain => {
                let Some(target) = next_stop(slots, current, !modifiers.shift()) else {
                    return Effect::Ignored;
                };
                self.set(target, slots);
                Effect::Moved
            }
            Key::Named(Named::Enter | Named::Space) | Key::Character(_)
                if plain && is_activation(key) =>
            {
                match (current, slot) {
                    (Some(index), Some(slot))
                        if slot.enabled
                            && matches!(slot.kind, Kind::Press | Kind::Radio | Kind::List) =>
                    {
                        self.visible = true;
                        Effect::Press(index)
                    }
                    _ => Effect::Ignored,
                }
            }
            Key::Named(
                named @ (Named::ArrowLeft | Named::ArrowRight | Named::ArrowUp | Named::ArrowDown),
            ) if plain && !modifiers.shift() => {
                let (Some(index), Some(slot)) = (current, slot) else {
                    return Effect::Ignored;
                };
                let delta: i32 = match named {
                    Named::ArrowLeft | Named::ArrowUp => -1,
                    _ => 1,
                };
                match slot.kind {
                    Kind::Radio => match group_step(slots, index, delta as isize) {
                        Some(target) => {
                            self.set(target, slots);
                            Effect::Choose(target)
                        }
                        None => Effect::Ignored,
                    },
                    Kind::List if matches!(named, Named::ArrowUp | Named::ArrowDown) => {
                        match group_step(slots, index, delta as isize) {
                            Some(target) => {
                                self.set(target, slots);
                                Effect::Moved
                            }
                            None => Effect::Ignored,
                        }
                    }
                    // Left and Down make less, Right and Up more.
                    Kind::Adjust if slot.enabled => {
                        let step = match named {
                            Named::ArrowLeft | Named::ArrowDown => -1,
                            _ => 1,
                        };
                        self.visible = true;
                        Effect::Adjust(index, step)
                    }
                    _ => Effect::Ignored,
                }
            }
            _ => Effect::Ignored,
        }
    }
}

/// Space (as a character or a named key); Enter.
fn is_activation(key: &Key) -> bool {
    matches!(key, Key::Named(Named::Enter | Named::Space))
        || matches!(key, Key::Character(text) if text.as_str() == " ")
}

// ---------------------------------------------------------------------------
// Building: registering slots while a view is built
// ---------------------------------------------------------------------------

/// The overlays that have focus slots; each keeps the slots of its last view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    Settings,
    HostDialog,
    /// The editor of a host's note.
    HostNote,
    PasteConfirm,
    RunConfirm,
    LinkConfirm,
    /// The question whether a paired device may connect.
    RemoteConfirm,
    /// The approval card of a script's request for secrets.
    SecretAccess,
    /// The question card of the rights engine.
    RightsPrompt,
    /// The question before a snippet goes to panes it is not meant for.
    SnippetScopeConfirm,
    WhatsNew,
    Bars,
    /// The AI agent's panel in the sidebar.
    Agent,
    SnippetCard,
    /// The confirmation before a runbook step runs.
    RunbookCard,
    /// The question before protected tabs are closed.
    CloseConfirm,
    /// The question before a group action ends running connections.
    GroupConfirm,
    /// The overview of failed connections.
    Failures,
    /// The list of SSH tunnels.
    Tunnels,
    /// The card "Evidence logs".
    EvidenceLogs,
    /// The table view of a command block's output.
    Table,
    /// The secret card.
    SecretCard,
    /// The comparison of two outputs.
    OutDiff,
    /// The decoder card (SOC tools).
    Decoder,
    /// The IOC card (SOC tools).
    Iocs,
    /// The file dialog of a plugin.
    FileDialog,
    /// The card "Documentation from command blocks".
    Docs,
    /// The card of watch mode.
    Watch,
    /// The card "Case file".
    Case,
    /// The card "Timeline".
    Timeline,
    /// The card "Triage sets".
    Triage,
}

/// What a control sends when it is activated or adjusted.
pub struct Actions {
    press: Option<Box<dyn Any>>,
    minus: Option<Box<dyn Any>>,
    plus: Option<Box<dyn Any>>,
}

struct Frame {
    scope: Scope,
    slots: Vec<Slot>,
    actions: Vec<Actions>,
    /// The slot the ring is drawn on.
    shown: Option<usize>,
    /// Groups handed out so far.
    groups: u32,
}

thread_local! {
    static BUILDING: RefCell<Option<Frame>> = const { RefCell::new(None) };
    /// The slots of each scope as last built, per window (each window has its own overlays).
    static LAST: RefCell<HashMap<(u64, Scope), Frame>> = RefCell::new(HashMap::new());
    /// The window whose overlays are built or handled now (see `set_window`).
    static WINDOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The window the following builds and key handling are for (the app sets it before it draws a
/// window or handles a message of one).
pub fn set_window(window: u64) {
    WINDOW.with(|current| current.set(window));
}

fn key(scope: Scope) -> (u64, Scope) {
    (WINDOW.with(std::cell::Cell::get), scope)
}

/// Forgets everything of the window `window` (it closed).
pub fn forget_window(window: u64) {
    LAST.with(|last| last.borrow_mut().retain(|(of, _), _| *of != window));
}

/// Runs `build` (which creates the controls of one overlay) and keeps the slots they
/// registered as the slots of `scope`. `shown` is where the ring is drawn.
pub fn scoped<T>(scope: Scope, shown: Option<usize>, build: impl FnOnce() -> T) -> T {
    let previous = BUILDING.with(|building| {
        building.replace(Some(Frame {
            scope,
            slots: Vec::new(),
            actions: Vec::new(),
            shown,
            groups: 0,
        }))
    });
    let result = build();
    let frame = BUILDING.with(|building| building.replace(previous));
    if let Some(frame) = frame {
        LAST.with(|last| last.borrow_mut().insert(key(scope), frame));
    }
    result
}

/// The slots `scope` registered when it was last built.
pub fn slots(scope: Scope) -> Vec<Slot> {
    LAST.with(|last| {
        last.borrow()
            .get(&key(scope))
            .map(|frame| frame.slots.clone())
            .unwrap_or_default()
    })
}

/// Forgets the slots of `scope` (its overlay closed).
pub fn clear(scope: Scope) {
    LAST.with(|last| {
        last.borrow_mut().remove(&key(scope));
    });
}

/// The message slot `index` of `scope` sends when pressed.
pub fn press<M: Clone + 'static>(scope: Scope, index: usize) -> Option<M> {
    action(scope, index, |actions| &actions.press)
}

/// A key for the buttons of a card in `scope` whose focus is `ring`: Tab moves between them,
/// Enter and Space press the focused one. Before the card's first frame it has no buttons yet;
/// then the key in `early` gives its message (the card's default). The message to handle, if any.
pub fn card_key<M: Clone + 'static>(
    ring: &mut Ring,
    scope: Scope,
    key: &Key,
    modifiers: Modifiers,
    early: (Named, M),
) -> Option<M> {
    let slots = slots(scope);
    if slots.is_empty() && matches!(key, Key::Named(named) if *named == early.0) {
        return Some(early.1);
    }
    match ring.key(key, modifiers, &slots) {
        Effect::Press(index) => press(scope, index),
        _ => None,
    }
}

/// The message slot `index` of `scope` sends for a step down (`delta < 0`) or up.
pub fn adjust<M: Clone + 'static>(scope: Scope, index: usize, delta: i32) -> Option<M> {
    if delta < 0 {
        action(scope, index, |actions| &actions.minus)
    } else {
        action(scope, index, |actions| &actions.plus)
    }
}

fn action<M: Clone + 'static>(
    scope: Scope,
    index: usize,
    pick: impl Fn(&Actions) -> &Option<Box<dyn Any>>,
) -> Option<M> {
    LAST.with(|last| {
        let last = last.borrow();
        let actions = last.get(&key(scope))?.actions.get(index)?;
        pick(actions).as_ref()?.downcast_ref::<M>().cloned()
    })
}

/// A new group number for controls that belong together (0 outside a build: no group).
pub fn new_group() -> u32 {
    BUILDING.with(|building| {
        building.borrow_mut().as_mut().map_or(0, |frame| {
            frame.groups += 1;
            frame.groups
        })
    })
}

/// A control to register: what it is and what it sends.
pub struct Spec<M> {
    pub slot: Slot,
    press: Option<M>,
    minus: Option<M>,
    plus: Option<M>,
}

impl<M: Clone + 'static> Spec<M> {
    /// A button or switch; `None` = disabled.
    pub fn press(message: Option<M>) -> Self {
        Self {
            slot: Slot {
                enabled: message.is_some(),
                ..Slot::press()
            },
            press: message,
            minus: None,
            plus: None,
        }
    }

    /// One choice of a group; Tab stops only at the `chosen` one.
    pub fn radio(group: u32, chosen: bool, message: M) -> Self {
        Self {
            slot: Slot {
                kind: Kind::Radio,
                enabled: true,
                tab_stop: chosen,
                group,
                text: None,
            },
            press: Some(message),
            minus: None,
            plus: None,
        }
    }

    /// A row of a list (all rows of the list share the group).
    pub fn list_row(group: u32, message: Option<M>) -> Self {
        Self {
            slot: Slot {
                kind: Kind::List,
                enabled: message.is_some(),
                tab_stop: true,
                group,
                text: None,
            },
            press: message,
            minus: None,
            plus: None,
        }
    }

    /// A value with steps down and up (`None`: at the limit).
    pub fn adjust(minus: Option<M>, plus: Option<M>) -> Self {
        Self {
            slot: Slot {
                kind: Kind::Adjust,
                enabled: minus.is_some() || plus.is_some(),
                ..Slot::press()
            },
            press: None,
            minus,
            plus,
        }
    }

    /// A text field or editor with the given widget id.
    pub fn text(id: Id) -> Self {
        Self {
            slot: Slot {
                kind: Kind::Text,
                text: Some(id),
                ..Slot::press()
            },
            press: None,
            minus: None,
            plus: None,
        }
    }
}

fn boxed<M: 'static>(message: Option<M>) -> Option<Box<dyn Any>> {
    message.map(|message| Box::new(message) as Box<dyn Any>)
}

/// A registered control: where the ring is, and the id of its frame (for scrolling).
pub struct Registered {
    pub focused: bool,
    pub id: Option<Id>,
}

/// Registers a control. Does nothing outside [`scoped`].
pub fn register_with_id<M: Clone + 'static>(spec: Spec<M>) -> Registered {
    BUILDING.with(|building| {
        let mut building = building.borrow_mut();
        let Some(frame) = building.as_mut() else {
            return Registered {
                focused: false,
                id: None,
            };
        };
        let index = frame.slots.len();
        frame.slots.push(spec.slot);
        frame.actions.push(Actions {
            press: boxed(spec.press),
            minus: boxed(spec.minus),
            plus: boxed(spec.plus),
        });
        Registered {
            focused: frame.shown == Some(index),
            id: Some(slot_id(frame.scope, index)),
        }
    })
}

/// How many controls have registered so far in the build (`None` outside [`scoped`]); with
/// [`ring_since`] and [`forget_since`] a long list registers the rows it does not build (so
/// the slots keep their numbers while it scrolls) and still builds the one with the ring.
pub fn mark() -> Option<usize> {
    BUILDING.with(|building| building.borrow().as_ref().map(|frame| frame.slots.len()))
}

/// Whether the ring is on a control registered after `mark`.
pub fn ring_since(mark: Option<usize>) -> bool {
    let Some(mark) = mark else {
        return false;
    };
    BUILDING.with(|building| {
        building.borrow().as_ref().is_some_and(|frame| {
            frame
                .shown
                .is_some_and(|shown| shown >= mark && shown < frame.slots.len())
        })
    })
}

/// Takes back the registrations made after `mark`.
pub fn forget_since(mark: Option<usize>) {
    let Some(mark) = mark else {
        return;
    };
    BUILDING.with(|building| {
        if let Some(frame) = building.borrow_mut().as_mut() {
            frame.slots.truncate(mark);
            frame.actions.truncate(mark);
        }
    });
}

/// Turns off the controls registered before `mark`: a dialog on top of a page keeps the slot
/// numbers (the page below stays built) but Tab and the arrows pass over the page.
pub fn disable_before(mark: Option<usize>) {
    let Some(mark) = mark else {
        return;
    };
    BUILDING.with(|building| {
        if let Some(frame) = building.borrow_mut().as_mut() {
            for slot in frame.slots.iter_mut().take(mark) {
                slot.enabled = false;
                slot.tab_stop = false;
            }
        }
    });
}

/// Registers a control; true if the ring is on it.
#[cfg(test)]
pub fn register<M: Clone + 'static>(spec: Spec<M>) -> bool {
    register_with_id(spec).focused
}

/// Registers `element` as a control and draws the ring around it if it has the focus.
pub fn control<'a, M: Clone + 'static>(
    element: impl Into<Element<'a, M>>,
    spec: Spec<M>,
    radius: f32,
) -> Element<'a, M> {
    let registered = register_with_id(spec);
    ring_with_id(element, registered.focused, radius, registered.id)
}

/// Wraps `element` in the focus ring: a frame of constant size (so the layout does not
/// move when the ring appears) with a 2 px outline in the ring colour while `focused`,
/// one pixel away from the element. `radius` is the radius of the element.
pub fn ring<'a, M: 'a>(
    element: impl Into<Element<'a, M>>,
    focused: bool,
    radius: f32,
) -> Element<'a, M> {
    ring_with_id(element, focused, radius, None)
}

fn ring_with_id<'a, M: 'a>(
    element: impl Into<Element<'a, M>>,
    focused: bool,
    radius: f32,
    id: Option<Id>,
) -> Element<'a, M> {
    let element = element.into();
    let size = element.as_widget().size();
    let width = dim::focus_ring_width();
    let mut frame = container(element)
        .padding(dim::focus_ring_room())
        .width(size.width)
        .height(size.height);
    if let Some(id) = id {
        frame = frame.id(id);
    }
    frame
        .style(move |_| container::Style {
            background: None::<Background>,
            border: Border {
                color: if focused {
                    theme::tokens().focus_ring
                } else {
                    iced::Color::TRANSPARENT
                },
                width,
                radius: (radius + dim::focus_ring_room()).into(),
            },
            ..container::Style::default()
        })
        .into()
}

// ---------------------------------------------------------------------------
// Acting on a move
// ---------------------------------------------------------------------------

/// Gives the iced focus to the text field of slot `index`, or takes it away from any
/// text field if the slot is not one (so typing does not go to a field the ring left).
pub fn move_task<M: Send + 'static>(slots: &[Slot], index: usize) -> Task<M> {
    match slots.get(index).and_then(|slot| slot.text.clone()) {
        Some(id) => iced::widget::operation::focus(id),
        None => release_text(),
    }
}

/// Takes the iced focus away from every text field.
pub fn release_text<M: Send + 'static>() -> Task<M> {
    iced::widget::operation::focus(Id::unique())
}

/// What [`focused_text_field`] gives for a focused field that has no id.
pub const ANONYMOUS_FIELD: &str = "focus-anonymous-field";

/// The text field that has the iced focus, `None` if none has (iced's `find_focused` gives no
/// answer at all then, so a field that lost the focus to a click elsewhere would go unnoticed).
pub fn focused_text_field() -> impl iced::advanced::widget::Operation<Option<Id>> {
    use iced::advanced::widget::operation::{Focusable, Operation, Outcome};

    struct FocusedField(Option<Id>);

    impl Operation<Option<Id>> for FocusedField {
        fn focusable(
            &mut self,
            id: Option<&Id>,
            _bounds: iced::Rectangle,
            state: &mut dyn Focusable,
        ) {
            if state.is_focused() {
                // A field without an id still has the focus: the keys are its own.
                self.0 = Some(id.cloned().unwrap_or_else(|| Id::from(ANONYMOUS_FIELD)));
            }
        }

        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<Id>>)) {
            operate(self);
        }

        fn finish(&self) -> Outcome<Option<Id>> {
            Outcome::Some(self.0.clone())
        }
    }

    FocusedField(None)
}

// ---------------------------------------------------------------------------
// Scrolling the focused control into view
// ---------------------------------------------------------------------------

/// The id of the ring frame of slot `index`; the frame is findable by it for scrolling.
pub fn slot_id(scope: Scope, index: usize) -> Id {
    Id::from(format!("focus-{scope:?}-{index}"))
}

/// Scrolls the scrollable `scroll` so that the frame `target` is fully visible. A target
/// inside a scrollable within `scroll` (a long list in its own box) scrolls that one too.
pub fn scroll_into_view<M: Send + 'static>(scroll: Id, target: Id) -> Task<M> {
    let find = Find {
        scroll,
        target,
        viewport: None,
        stack: Vec::new(),
        pending: None,
        found: None,
    };
    iced::advanced::widget::operate(find).then(|moves: Vec<(Id, f32)>| {
        Task::batch(moves.into_iter().map(|(id, offset)| {
            iced::widget::operation::scroll_to(
                id,
                iced::widget::operation::AbsoluteOffset {
                    x: None,
                    y: Some(offset),
                },
            )
        }))
    })
}

/// How far (design pixels) a control keeps from the edge of the scrolled area.
const SCROLL_MARGIN: f32 = 12.0;

/// The new scroll offset that shows `target` (position and height inside the content)
/// in a viewport of `height` scrolled to `offset`; `None` if it is visible already.
pub fn offset_for(offset: f32, height: f32, target_top: f32, target_height: f32) -> Option<f32> {
    let margin = dim::scaled(SCROLL_MARGIN).min(height / 4.0);
    if target_top - margin < offset {
        Some((target_top - margin).max(0.0))
    } else if target_top + target_height + margin > offset + height {
        Some((target_top + target_height + margin - height).max(0.0))
    } else {
        None
    }
}

/// A scrollable as an operation sees it: id, bounds, the bounds of its content and the
/// scroll offset (bounds are those of the layout, not moved by any scrolling).
#[derive(Clone, Debug)]
struct Scrolled {
    id: Option<Id>,
    bounds: iced::Rectangle,
    content: iced::Rectangle,
    offset: f32,
}

struct Find {
    scroll: Id,
    target: Id,
    /// The scrollable `scroll`.
    viewport: Option<Scrolled>,
    /// The scrollables whose content is being walked, outermost first.
    stack: Vec<Scrolled>,
    /// The scrollable whose content comes next (an operation sees the scrollable first and
    /// then walks into its content).
    pending: Option<Scrolled>,
    /// The frame, and the scrollables inside `scroll` that hold it (outermost first).
    found: Option<(iced::Rectangle, Vec<Scrolled>)>,
}

/// The scroll moves that show `found` (a frame in the content of `outer`, or in the content
/// of the scrollable `holder` inside it): `holder` first, then `outer`.
fn moves_for(
    outer: &Scrolled,
    holder: Option<&Scrolled>,
    found: iced::Rectangle,
) -> Vec<(Id, f32)> {
    let mut moves = Vec::new();
    // Where the frame is in the content of `outer` once its own box shows it.
    let top = match holder {
        Some(scroll) => {
            let within = found.y - scroll.content.y;
            let offset = match offset_for(scroll.offset, scroll.bounds.height, within, found.height)
            {
                Some(new) => {
                    if let Some(id) = &scroll.id {
                        moves.push((id.clone(), new));
                    }
                    new
                }
                None => scroll.offset,
            };
            scroll.bounds.y + within - offset
        }
        None => found.y,
    };
    if let (Some(id), Some(new)) = (
        outer.id.clone(),
        offset_for(
            outer.offset,
            outer.bounds.height,
            top - outer.content.y,
            found.height,
        ),
    ) {
        moves.push((id, new));
    }
    moves
}

impl iced::advanced::widget::Operation<Vec<(Id, f32)>> for Find {
    fn traverse(
        &mut self,
        operate: &mut dyn FnMut(&mut dyn iced::advanced::widget::Operation<Vec<(Id, f32)>>),
    ) {
        let entered = self.pending.take();
        let inside = entered.is_some();
        if let Some(scroll) = entered {
            self.stack.push(scroll);
        }
        operate(self);
        if inside {
            self.stack.pop();
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: iced::Rectangle) {
        self.pending = None;
        if self.found.is_some() || id != Some(&self.target) {
            return;
        }
        let Some(outer) = self
            .stack
            .iter()
            .position(|scroll| scroll.id.as_ref() == Some(&self.scroll))
        else {
            return;
        };
        self.found = Some((bounds, self.stack[outer + 1..].to_vec()));
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: iced::Rectangle,
        content_bounds: iced::Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        let scrolled = Scrolled {
            id: id.cloned(),
            bounds,
            content: content_bounds,
            offset: translation.y,
        };
        if id == Some(&self.scroll) {
            self.viewport = Some(scrolled.clone());
        }
        self.pending = Some(scrolled);
    }

    fn finish(&self) -> iced::advanced::widget::operation::Outcome<Vec<(Id, f32)>> {
        use iced::advanced::widget::operation::Outcome;
        let (Some(outer), Some((found, holders))) = (&self.viewport, &self.found) else {
            return Outcome::None;
        };
        // The innermost box that can be scrolled by its id.
        let holder = holders.iter().rev().find(|scroll| scroll.id.is_some());
        let moves = moves_for(outer, holder, *found);
        if moves.is_empty() {
            Outcome::None
        } else {
            Outcome::Some(moves)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Length;

    fn slot(kind: Kind) -> Slot {
        Slot {
            kind,
            ..Slot::press()
        }
    }

    fn radio(group: u32, chosen: bool) -> Slot {
        Slot {
            kind: Kind::Radio,
            enabled: true,
            tab_stop: chosen,
            group,
            text: None,
        }
    }

    fn tab() -> Key {
        Key::Named(Named::Tab)
    }

    fn named(named: Named) -> Key {
        Key::Named(named)
    }

    #[test]
    fn tab_wraps_in_both_directions() {
        let slots = vec![slot(Kind::Press); 3];
        assert_eq!(next_stop(&slots, None, true), Some(0));
        assert_eq!(next_stop(&slots, None, false), Some(2));
        assert_eq!(next_stop(&slots, Some(2), true), Some(0));
        assert_eq!(next_stop(&slots, Some(0), false), Some(2));
        assert_eq!(next_stop(&slots, Some(1), true), Some(2));
        assert_eq!(next_stop(&slots, Some(1), false), Some(0));
        assert_eq!(next_stop(&[], None, true), None);
    }

    #[test]
    fn disabled_controls_and_inner_group_members_are_skipped() {
        let mut slots = vec![
            slot(Kind::Press),
            radio(1, false),
            radio(1, true),
            radio(1, false),
            slot(Kind::Press),
            slot(Kind::Press),
        ];
        slots[4].enabled = false;
        // 0 -> the chosen radio (2) -> 5 (4 is disabled) -> 0
        assert_eq!(next_stop(&slots, Some(0), true), Some(2));
        assert_eq!(next_stop(&slots, Some(2), true), Some(5));
        assert_eq!(next_stop(&slots, Some(5), true), Some(0));
        assert_eq!(next_stop(&slots, Some(5), false), Some(2));
        assert_eq!(next_stop(&slots, Some(2), false), Some(0));
        // Nothing to stop at.
        let none = vec![
            Slot {
                enabled: false,
                ..Slot::press()
            };
            2
        ];
        assert_eq!(next_stop(&none, Some(0), true), None);
    }

    #[test]
    fn a_single_control_keeps_the_focus() {
        let slots = vec![slot(Kind::Press)];
        assert_eq!(next_stop(&slots, Some(0), true), Some(0));
        assert_eq!(next_stop(&slots, Some(0), false), Some(0));
    }

    #[test]
    fn group_steps_wrap_inside_the_group() {
        let slots = vec![
            slot(Kind::Press),
            radio(1, true),
            radio(1, false),
            radio(1, false),
            slot(Kind::Press),
        ];
        assert_eq!(group_step(&slots, 1, 1), Some(2));
        assert_eq!(group_step(&slots, 3, 1), Some(1));
        assert_eq!(group_step(&slots, 1, -1), Some(3));
        assert_eq!(group_step(&slots, 0, 1), None, "not in a group");
        let single = vec![radio(1, true)];
        assert_eq!(group_step(&single, 0, 1), None);
    }

    #[test]
    fn tab_moves_and_shows_the_ring() {
        let slots = vec![slot(Kind::Press), slot(Kind::Press)];
        let mut ring = Ring::default();
        assert_eq!(ring.shown(), None);
        assert_eq!(ring.key(&tab(), Modifiers::empty(), &slots), Effect::Moved);
        assert_eq!(ring.shown(), Some(0));
        assert_eq!(ring.key(&tab(), Modifiers::empty(), &slots), Effect::Moved);
        assert_eq!(ring.shown(), Some(1));
        assert_eq!(ring.key(&tab(), Modifiers::SHIFT, &slots), Effect::Moved);
        assert_eq!(ring.shown(), Some(0));
        assert_eq!(ring.key(&tab(), Modifiers::SHIFT, &slots), Effect::Moved);
        assert_eq!(ring.shown(), Some(1), "Shift+Tab wraps to the end");
        ring.reset();
        assert_eq!(ring.current(), None);
        assert_eq!(ring.key(&tab(), Modifiers::SHIFT, &slots), Effect::Moved);
        assert_eq!(
            ring.current(),
            Some(1),
            "Shift+Tab from nothing starts at the end"
        );
    }

    #[test]
    fn a_ring_that_starts_somewhere_is_hidden_until_a_key() {
        let slots = vec![slot(Kind::Press), slot(Kind::Press)];
        let mut ring = Ring::starting_at(1);
        assert_eq!((ring.current(), ring.shown()), (Some(1), None));
        assert_eq!(
            ring.key(&named(Named::Enter), Modifiers::empty(), &slots),
            Effect::Press(1)
        );
        assert_eq!(ring.shown(), Some(1));
    }

    #[test]
    fn enter_and_space_press_buttons_and_radios_only() {
        let slots = vec![
            slot(Kind::Press),
            radio(1, true),
            slot(Kind::Text),
            slot(Kind::Adjust),
        ];
        let mut ring = Ring::default();
        for (index, expected) in [
            (0, Effect::Press(0)),
            (1, Effect::Press(1)),
            (2, Effect::Ignored),
            (3, Effect::Ignored),
        ] {
            ring.set(index, &slots);
            assert_eq!(
                ring.key(&named(Named::Enter), Modifiers::empty(), &slots),
                expected
            );
            assert_eq!(
                ring.key(&named(Named::Space), Modifiers::empty(), &slots),
                expected
            );
            assert_eq!(
                ring.key(&Key::Character(" ".into()), Modifiers::empty(), &slots),
                expected
            );
        }
        // Ctrl+Enter is not an activation.
        ring.set(0, &slots);
        assert_eq!(
            ring.key(&named(Named::Enter), Modifiers::CTRL, &slots),
            Effect::Ignored
        );
        // A disabled control does nothing.
        let disabled = vec![Slot {
            enabled: false,
            ..Slot::press()
        }];
        let mut ring = Ring::starting_at(0);
        assert_eq!(
            ring.key(&named(Named::Enter), Modifiers::empty(), &disabled),
            Effect::Ignored
        );
    }

    #[test]
    fn arrows_choose_within_a_group_and_step_values() {
        let slots = vec![
            radio(1, false),
            radio(1, true),
            radio(1, false),
            slot(Kind::Adjust),
        ];
        let mut ring = Ring::default();
        ring.set(1, &slots);
        assert_eq!(
            ring.key(&named(Named::ArrowRight), Modifiers::empty(), &slots),
            Effect::Choose(2)
        );
        assert_eq!(ring.current(), Some(2));
        assert_eq!(
            ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
            Effect::Choose(0),
            "wraps"
        );
        assert_eq!(
            ring.key(&named(Named::ArrowUp), Modifiers::empty(), &slots),
            Effect::Choose(2)
        );
        assert_eq!(
            ring.key(&named(Named::ArrowLeft), Modifiers::empty(), &slots),
            Effect::Choose(1)
        );
        ring.set(3, &slots);
        assert_eq!(
            ring.key(&named(Named::ArrowLeft), Modifiers::empty(), &slots),
            Effect::Adjust(3, -1)
        );
        assert_eq!(
            ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
            Effect::Adjust(3, -1)
        );
        assert_eq!(
            ring.key(&named(Named::ArrowRight), Modifiers::empty(), &slots),
            Effect::Adjust(3, 1)
        );
        assert_eq!(
            ring.key(&named(Named::ArrowUp), Modifiers::empty(), &slots),
            Effect::Adjust(3, 1)
        );
    }

    #[test]
    fn up_and_down_walk_a_list_without_pressing() {
        let list = |_: usize| Slot {
            kind: Kind::List,
            enabled: true,
            tab_stop: true,
            group: 2,
            text: None,
        };
        let slots = vec![list(0), slot(Kind::Press), list(1), list(2)];
        let mut ring = Ring::default();
        ring.set(0, &slots);
        assert_eq!(
            ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
            Effect::Moved
        );
        assert_eq!(
            ring.current(),
            Some(2),
            "the button between the rows is not part of the list"
        );
        assert_eq!(
            ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
            Effect::Moved
        );
        assert_eq!(
            ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
            Effect::Moved
        );
        assert_eq!(ring.current(), Some(0), "wraps");
        assert_eq!(
            ring.key(&named(Named::ArrowUp), Modifiers::empty(), &slots),
            Effect::Moved
        );
        assert_eq!(ring.current(), Some(3));
        assert_eq!(
            ring.key(&named(Named::ArrowLeft), Modifiers::empty(), &slots),
            Effect::Ignored
        );
        assert_eq!(
            ring.key(&named(Named::Enter), Modifiers::empty(), &slots),
            Effect::Press(3)
        );
    }

    #[test]
    fn arrows_do_nothing_on_plain_buttons_and_text() {
        let slots = vec![slot(Kind::Press), slot(Kind::Text)];
        let mut ring = Ring::default();
        for index in 0..2 {
            ring.set(index, &slots);
            assert_eq!(
                ring.key(&named(Named::ArrowLeft), Modifiers::empty(), &slots),
                Effect::Ignored
            );
            assert_eq!(
                ring.key(&named(Named::ArrowDown), Modifiers::empty(), &slots),
                Effect::Ignored
            );
        }
    }

    #[test]
    fn other_keys_are_ignored() {
        let slots = vec![slot(Kind::Press)];
        let mut ring = Ring::starting_at(0);
        for key in [
            Key::Character("a".into()),
            named(Named::Escape),
            named(Named::Backspace),
        ] {
            assert_eq!(
                ring.key(&key, Modifiers::empty(), &slots),
                Effect::Ignored,
                "{key:?}"
            );
        }
        // Ctrl+Tab belongs to the tab strip, not to the dialog.
        assert_eq!(ring.key(&tab(), Modifiers::CTRL, &slots), Effect::Ignored);
    }

    #[test]
    fn a_shorter_page_does_not_leave_the_ring_dangling() {
        let long = vec![slot(Kind::Press); 5];
        let short = vec![slot(Kind::Press); 2];
        let mut ring = Ring::default();
        ring.set(4, &long);
        assert_eq!(
            ring.key(&named(Named::Enter), Modifiers::empty(), &short),
            Effect::Ignored
        );
        assert_eq!(ring.key(&tab(), Modifiers::empty(), &short), Effect::Moved);
        assert_eq!(ring.current(), Some(0));
    }

    #[test]
    fn text_slots_remember_that_the_focus_is_in_them() {
        let slots = vec![
            slot(Kind::Press),
            Slot {
                kind: Kind::Text,
                text: Some(Id::new("x")),
                ..Slot::press()
            },
        ];
        let mut ring = Ring::default();
        ring.set(0, &slots);
        assert!(!ring.in_text());
        assert_eq!(ring.key(&tab(), Modifiers::empty(), &slots), Effect::Moved);
        assert!(ring.in_text());
        ring.leave_text();
        assert!(!ring.in_text());
    }

    #[test]
    fn building_registers_slots_in_order_and_activations_come_back() {
        scoped(Scope::Bars, Some(1), || {
            assert!(!register(Spec::press(Some(10u32))));
            assert!(
                register(Spec::press(Some(11u32))),
                "the shown slot is told so"
            );
            assert!(!register(Spec::<u32>::press(None)));
            assert!(!register(Spec::adjust(Some(1u32), None)));
            assert!(!register(Spec::radio(1, true, 5u32)));
        });
        let slots = slots(Scope::Bars);
        assert_eq!(slots.len(), 5);
        assert!(!slots[2].enabled, "no message: disabled");
        assert_eq!(slots[3].kind, Kind::Adjust);
        assert_eq!(slots[4].group, 1);
        assert_eq!(press::<u32>(Scope::Bars, 0), Some(10));
        assert_eq!(press::<u32>(Scope::Bars, 1), Some(11));
        assert_eq!(press::<u32>(Scope::Bars, 2), None);
        assert_eq!(adjust::<u32>(Scope::Bars, 3, -1), Some(1));
        assert_eq!(adjust::<u32>(Scope::Bars, 3, 1), None);
        assert_eq!(press::<u32>(Scope::Bars, 4), Some(5));
        // A message of another type is not handed out.
        assert_eq!(press::<String>(Scope::Bars, 0), None);
        clear(Scope::Bars);
        assert!(super::slots(Scope::Bars).is_empty());
    }

    #[test]
    fn registering_outside_a_build_does_nothing() {
        assert!(!register(Spec::press(Some(1u32))));
        assert!(slots(Scope::Settings).is_empty());
    }

    #[test]
    fn scopes_are_separate() {
        let _ = scoped(Scope::Settings, None, || register(Spec::press(Some(1u32))));
        let _ = scoped(Scope::HostDialog, None, || {
            register(Spec::press(Some(2u32)));
            register(Spec::press(Some(3u32)))
        });
        assert_eq!(slots(Scope::Settings).len(), 1);
        assert_eq!(slots(Scope::HostDialog).len(), 2);
        clear(Scope::Settings);
        clear(Scope::HostDialog);
    }

    #[test]
    fn scrolling_shows_a_hidden_control_with_a_margin() {
        theme::dim::with_ui_scale(100, || {
            // Visible: nothing to do.
            assert_eq!(offset_for(0.0, 400.0, 100.0, 30.0), None);
            // Below the viewport: scrolled so that it sits at the bottom with the margin.
            assert_eq!(
                offset_for(0.0, 400.0, 500.0, 30.0),
                Some(500.0 + 30.0 + SCROLL_MARGIN - 400.0)
            );
            // Above: scrolled so that it sits at the top with the margin.
            assert_eq!(
                offset_for(300.0, 400.0, 100.0, 30.0),
                Some(100.0 - SCROLL_MARGIN)
            );
            // Never negative.
            assert_eq!(offset_for(50.0, 400.0, 5.0, 30.0), Some(0.0));
        });
    }

    fn scrolled(
        id: Option<&'static str>,
        y: f32,
        height: f32,
        content: f32,
        offset: f32,
    ) -> Scrolled {
        Scrolled {
            id: id.map(Id::new),
            bounds: iced::Rectangle::new(iced::Point::new(0.0, y), iced::Size::new(100.0, height)),
            content: iced::Rectangle::new(
                iced::Point::new(0.0, y),
                iced::Size::new(100.0, content),
            ),
            offset,
        }
    }

    fn rect(y: f32, height: f32) -> iced::Rectangle {
        iced::Rectangle::new(iced::Point::new(0.0, y), iced::Size::new(50.0, height))
    }

    #[test]
    fn a_control_in_a_list_box_scrolls_the_box_and_then_the_page() {
        theme::dim::with_ui_scale(100, || {
            let page = scrolled(Some("page"), 0.0, 400.0, 2000.0, 0.0);
            // Directly on the page: only the page moves.
            assert_eq!(
                moves_for(&page, None, rect(900.0, 30.0)),
                vec![(Id::new("page"), 900.0 + 30.0 + SCROLL_MARGIN - 400.0)]
            );
            assert!(moves_for(&page, None, rect(100.0, 30.0)).is_empty());
            // In a box of 200 px at 100 px on the page whose content is 5000 px long: row at 3000.
            let list = scrolled(Some("list"), 100.0, 200.0, 5000.0, 0.0);
            let moves = moves_for(&page, Some(&list), rect(100.0 + 3000.0, 30.0));
            let inner = 3000.0 + 30.0 + SCROLL_MARGIN - 200.0;
            assert_eq!(moves, vec![(Id::new("list"), inner)]);
            // The box is below the page's view: the page follows to where the row now shows.
            let low = scrolled(Some("list"), 900.0, 200.0, 5000.0, 0.0);
            let moves = moves_for(&page, Some(&low), rect(900.0 + 20.0, 30.0));
            assert_eq!(
                moves,
                vec![(Id::new("page"), 900.0 + 20.0 + 30.0 + SCROLL_MARGIN - 400.0)]
            );
        });
    }

    #[test]
    fn the_ring_frame_builds_in_both_states_and_keeps_its_size_rule() {
        for focused in [false, true] {
            let element: Element<'_, ()> = ring(crate::present_view::text("x"), focused, 8.0);
            assert_eq!(element.as_widget().size().width, Length::Shrink);
            let element: Element<'_, ()> = ring(iced::widget::space::horizontal(), focused, 8.0);
            assert_eq!(element.as_widget().size().width, Length::Fill);
        }
    }
}
