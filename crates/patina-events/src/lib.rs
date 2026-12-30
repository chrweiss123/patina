// SPDX-License-Identifier: GPL-3.0-or-later
//! Typed events and the event bus.
//!
//! The interface is fixed in `docs/architecture-3.md`; change that page together with the code.
//!
//! Core and modules [`Bus::publish`] events; the app drains the bus on the UI thread and hands
//! each event to the subscribers that asked for it. Every subscriber has a bounded queue of its
//! own: a slow plugin loses its oldest events (counted), it never blocks the publisher or the
//! others. Pure data: no threads, no I/O, no time.
//!
//! # Guarantees
//! * **FIFO per subscriber**: a subscriber sees its events in the order they were published.
//! * **Bounded**: a queue holds at most its capacity; the oldest event goes first when it is
//!   full and `dropped` counts it. The number of subscribers is bounded, too, overall and per owner.
//! * **No text from the terminal**: [`Event::Output`] has a byte count only.
//! * **Hostile input**: a [`Event::Custom`] has a size limit; a path or a key that is too long
//!   is rejected when published (see [`EventError`], [`Stats::rejected`]).
//! * Rights are not decided here. The app asks the rights engine for `events.<kind>` in the
//!   delivery closure of [`Bus::drain`] and skips what is not allowed (see [`EventKind::right_name`]).

#![forbid(unsafe_code)]

use patina_ids::{valid_id, HostKey, ModuleId, PaneId, PaneKind, PluginId};
use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;

/// The longest name of a custom event.
pub const MAX_CUSTOM_NAME: usize = 64;
/// The most bytes of the data of a custom event (by convention JSON text).
pub const MAX_CUSTOM_DATA: usize = 16 * 1024;
/// The most bytes of a working directory.
pub const MAX_CWD: usize = 4096;
/// The most bytes of a setting key.
pub const MAX_SETTING_KEY: usize = 256;
/// The default size of a subscriber's queue.
pub const DEFAULT_QUEUE: usize = 1024;
/// The largest queue a subscriber can ask for.
pub const MAX_QUEUE: usize = 64 * 1024;
/// The most subscriptions of all owners together.
pub const MAX_SUBSCRIPTIONS: usize = 4096;
/// The most subscriptions of one owner.
pub const MAX_SUBSCRIPTIONS_PER_OWNER: usize = 64;

/// A mark of the shell integration (OSC 133 A, B, C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PromptMark {
    /// A: the prompt starts.
    PromptStart,
    /// B: the prompt ends, the command line starts.
    InputStart,
    /// C: the command's output starts.
    OutputStart,
}

/// What happened. Events are copied data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    PaneOpened {
        pane: PaneId,
        kind: PaneKind,
    },
    PaneClosed {
        pane: PaneId,
    },
    FocusChanged {
        pane: Option<PaneId>,
    },
    TitleChanged {
        pane: PaneId,
    },
    HostConnected {
        pane: PaneId,
        host: HostKey,
    },
    HostDisconnected {
        pane: PaneId,
        host: HostKey,
    },
    /// OSC 133 D.
    BlockFinished {
        pane: PaneId,
        block: u64,
        exit: Option<i32>,
        millis: u64,
    },
    /// OSC 7.
    CwdChanged {
        pane: PaneId,
        cwd: String,
    },
    PromptMark {
        pane: PaneId,
        mark: PromptMark,
    },
    /// That output arrived; the text itself needs the read right and is never in an event.
    Output {
        pane: PaneId,
        bytes: u32,
    },
    SettingChanged {
        key: String,
    },
    ModuleToggled {
        module: ModuleId,
        on: bool,
    },
    /// Extension point of modules and plugins: a name (`[a-z0-9._-]`, at most
    /// [`MAX_CUSTOM_NAME`]) and data of at most [`MAX_CUSTOM_DATA`] bytes (JSON text by
    /// convention; the bus does not parse it).
    Custom {
        name: String,
        data: String,
    },
}

/// The kinds of events, for filters and for rights.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EventKind {
    PaneOpened,
    PaneClosed,
    FocusChanged,
    TitleChanged,
    HostConnected,
    HostDisconnected,
    BlockFinished,
    CwdChanged,
    PromptMark,
    Output,
    SettingChanged,
    ModuleToggled,
    Custom,
}

impl EventKind {
    pub const ALL: [EventKind; 13] = [
        EventKind::PaneOpened,
        EventKind::PaneClosed,
        EventKind::FocusChanged,
        EventKind::TitleChanged,
        EventKind::HostConnected,
        EventKind::HostDisconnected,
        EventKind::BlockFinished,
        EventKind::CwdChanged,
        EventKind::PromptMark,
        EventKind::Output,
        EventKind::SettingChanged,
        EventKind::ModuleToggled,
        EventKind::Custom,
    ];

    /// The name of the kind: `pane.opened`, `block.finished`, ... The right to receive it is
    /// `events.<name>` (see [`EventKind::right_name`]).
    pub fn name(self) -> &'static str {
        match self {
            EventKind::PaneOpened => "pane.opened",
            EventKind::PaneClosed => "pane.closed",
            EventKind::FocusChanged => "focus.changed",
            EventKind::TitleChanged => "title.changed",
            EventKind::HostConnected => "host.connected",
            EventKind::HostDisconnected => "host.disconnected",
            EventKind::BlockFinished => "block.finished",
            EventKind::CwdChanged => "cwd.changed",
            EventKind::PromptMark => "prompt.mark",
            EventKind::Output => "output",
            EventKind::SettingChanged => "setting.changed",
            EventKind::ModuleToggled => "module.toggled",
            EventKind::Custom => "custom",
        }
    }

    pub fn parse(name: &str) -> Option<EventKind> {
        EventKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The right the rights engine is asked for: `events.pane.opened`, `events.custom`, ...
    pub fn right_name(self) -> String {
        format!("events.{}", self.name())
    }
}

/// Why an event was not accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventError {
    /// The name of a custom event is empty, too long or not `[a-z0-9._-]`.
    BadName,
    /// The data of a custom event is longer than [`MAX_CUSTOM_DATA`].
    DataTooLong,
    /// A working directory longer than [`MAX_CWD`], or a setting key longer than [`MAX_SETTING_KEY`].
    TooLong,
}

impl fmt::Display for EventError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EventError::BadName => "the name of a custom event is not valid",
            EventError::DataTooLong => "the data of a custom event is too long",
            EventError::TooLong => "a text of the event is too long",
        })
    }
}
impl std::error::Error for EventError {}

impl Event {
    /// A custom event; refuses a bad name or too much data.
    pub fn custom(name: &str, data: &str) -> Result<Event, EventError> {
        let e = Event::Custom {
            name: name.to_owned(),
            data: data.to_owned(),
        };
        e.validate().map(|()| e)
    }

    pub fn kind(&self) -> EventKind {
        match self {
            Event::PaneOpened { .. } => EventKind::PaneOpened,
            Event::PaneClosed { .. } => EventKind::PaneClosed,
            Event::FocusChanged { .. } => EventKind::FocusChanged,
            Event::TitleChanged { .. } => EventKind::TitleChanged,
            Event::HostConnected { .. } => EventKind::HostConnected,
            Event::HostDisconnected { .. } => EventKind::HostDisconnected,
            Event::BlockFinished { .. } => EventKind::BlockFinished,
            Event::CwdChanged { .. } => EventKind::CwdChanged,
            Event::PromptMark { .. } => EventKind::PromptMark,
            Event::Output { .. } => EventKind::Output,
            Event::SettingChanged { .. } => EventKind::SettingChanged,
            Event::ModuleToggled { .. } => EventKind::ModuleToggled,
            Event::Custom { .. } => EventKind::Custom,
        }
    }

    /// The pane the event is about; `None` for events of no pane (and `FocusChanged` to none).
    pub fn pane(&self) -> Option<PaneId> {
        match self {
            Event::PaneOpened { pane, .. }
            | Event::PaneClosed { pane }
            | Event::TitleChanged { pane }
            | Event::HostConnected { pane, .. }
            | Event::HostDisconnected { pane, .. }
            | Event::BlockFinished { pane, .. }
            | Event::CwdChanged { pane, .. }
            | Event::PromptMark { pane, .. }
            | Event::Output { pane, .. } => Some(*pane),
            Event::FocusChanged { pane } => *pane,
            Event::SettingChanged { .. } | Event::ModuleToggled { .. } | Event::Custom { .. } => {
                None
            }
        }
    }

    /// The bounds of the texts in the event.
    pub fn validate(&self) -> Result<(), EventError> {
        match self {
            Event::Custom { name, data } => {
                if name.len() > MAX_CUSTOM_NAME || !valid_id(name) {
                    Err(EventError::BadName)
                } else if data.len() > MAX_CUSTOM_DATA {
                    Err(EventError::DataTooLong)
                } else {
                    Ok(())
                }
            }
            Event::CwdChanged { cwd, .. } if cwd.len() > MAX_CWD => Err(EventError::TooLong),
            Event::SettingChanged { key } if key.len() > MAX_SETTING_KEY => {
                Err(EventError::TooLong)
            }
            _ => Ok(()),
        }
    }
}

/// Who receives events. A module is built in; a plugin and its Lua script are two subscribers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subscriber {
    Module(ModuleId),
    Plugin(PluginId),
    Lua(PluginId),
}

/// What a subscriber wants.
///
/// * `kinds`: `None` is every kind. Otherwise only these.
/// * `custom`: for [`Event::Custom`], the names wanted; empty is every name.
/// * `panes`: `None` is every pane and events of no pane. Otherwise only events about these
///   panes; an event of no pane (a setting, a module switch, a custom event) does not pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub kinds: Option<BTreeSet<EventKind>>,
    pub custom: BTreeSet<String>,
    pub panes: Option<BTreeSet<PaneId>>,
}

impl Filter {
    /// Everything.
    pub fn all() -> Filter {
        Filter::default()
    }

    /// These kinds, every pane.
    pub fn kinds(kinds: impl IntoIterator<Item = EventKind>) -> Filter {
        Filter {
            kinds: Some(kinds.into_iter().collect()),
            ..Filter::default()
        }
    }

    /// Only events about these panes.
    pub fn on_panes(mut self, panes: impl IntoIterator<Item = PaneId>) -> Filter {
        self.panes = Some(panes.into_iter().collect());
        self
    }

    /// Only custom events of these names (and the kinds are `Custom`).
    pub fn custom_names<'a>(names: impl IntoIterator<Item = &'a str>) -> Filter {
        Filter {
            kinds: Some(BTreeSet::from([EventKind::Custom])),
            custom: names.into_iter().map(str::to_owned).collect(),
            panes: None,
        }
    }

    pub fn matches(&self, e: &Event) -> bool {
        if let Some(kinds) = &self.kinds {
            if !kinds.contains(&e.kind()) {
                return false;
            }
        }
        if let Event::Custom { name, .. } = e {
            if !self.custom.is_empty() && !self.custom.contains(name) {
                return false;
            }
        }
        match (&self.panes, e.pane()) {
            (None, _) => true,
            (Some(panes), Some(pane)) => panes.contains(&pane),
            (Some(_), None) => false,
        }
    }
}

/// A subscription.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubId(pub u64);

/// Why a subscription was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BusError {
    /// [`MAX_SUBSCRIPTIONS`] overall.
    TooManySubscriptions,
    /// [`MAX_SUBSCRIPTIONS_PER_OWNER`] for this owner.
    TooManyForOwner,
}

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BusError::TooManySubscriptions => "too many event subscriptions",
            BusError::TooManyForOwner => "too many event subscriptions of this owner",
        })
    }
}
impl std::error::Error for BusError {}

/// Counters of the bus since it was made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Events accepted by [`Bus::publish`].
    pub published: u64,
    /// Events refused by [`Bus::try_publish`] (see [`EventError`]).
    pub rejected: u64,
    /// Events given to a delivery closure.
    pub delivered: u64,
    /// Events lost from full queues, all subscribers together.
    pub dropped: u64,
}

struct Sub {
    id: SubId,
    who: Subscriber,
    filter: Filter,
    capacity: usize,
    queue: VecDeque<Arc<Event>>,
    dropped: u64,
}

/// The queue of events. The app publishes into it from the code that sees things happen and
/// drains it on the UI thread.
#[derive(Default)]
pub struct Bus {
    subs: Vec<Sub>,
    next: u64,
    stats: Stats,
}

impl Bus {
    pub fn new() -> Bus {
        Bus::default()
    }

    /// Publishes an event to the queues of the subscribers whose filter matches. An event that
    /// breaks a bound (see [`Event::validate`]) is not published; it is counted in
    /// [`Stats::rejected`]. Use [`Bus::try_publish`] to learn why.
    pub fn publish(&mut self, e: Event) {
        let _ = self.try_publish(e);
    }

    /// [`Bus::publish`] that says why an event was refused.
    pub fn try_publish(&mut self, e: Event) -> Result<(), EventError> {
        if let Err(err) = e.validate() {
            self.stats.rejected += 1;
            return Err(err);
        }
        self.stats.published += 1;
        // One shared copy for all queues: a big custom event is not copied per subscriber.
        let mut shared: Option<Arc<Event>> = None;
        for sub in self.subs.iter_mut().filter(|s| s.filter.matches(&e)) {
            if sub.queue.len() >= sub.capacity {
                sub.queue.pop_front();
                sub.dropped += 1;
                self.stats.dropped += 1;
            }
            let arc = shared.get_or_insert_with(|| Arc::new(e.clone()));
            sub.queue.push_back(Arc::clone(arc));
        }
        Ok(())
    }

    /// Subscribes with the default queue of [`DEFAULT_QUEUE`] events.
    pub fn subscribe(&mut self, who: Subscriber, filter: Filter) -> Result<SubId, BusError> {
        self.subscribe_with(who, filter, DEFAULT_QUEUE)
    }

    /// Subscribes with a queue of `capacity` events (at least 1, at most [`MAX_QUEUE`]).
    pub fn subscribe_with(
        &mut self,
        who: Subscriber,
        filter: Filter,
        capacity: usize,
    ) -> Result<SubId, BusError> {
        if self.subs.len() >= MAX_SUBSCRIPTIONS {
            return Err(BusError::TooManySubscriptions);
        }
        if self.subs.iter().filter(|s| s.who == who).count() >= MAX_SUBSCRIPTIONS_PER_OWNER {
            return Err(BusError::TooManyForOwner);
        }
        let id = SubId(self.next);
        self.next += 1;
        self.subs.push(Sub {
            id,
            who,
            filter,
            capacity: capacity.clamp(1, MAX_QUEUE),
            queue: VecDeque::new(),
            dropped: 0,
        });
        Ok(id)
    }

    /// Ends one subscription and discards what was queued for it. `false` if there was none.
    pub fn unsubscribe(&mut self, id: SubId) -> bool {
        let before = self.subs.len();
        self.subs.retain(|s| s.id != id);
        self.subs.len() != before
    }

    /// Ends all subscriptions of one subscriber (a module that is switched off, a Lua script
    /// that ended).
    pub fn unsubscribe_owner(&mut self, who: &Subscriber) {
        self.subs.retain(|s| &s.who != who);
    }

    /// Ends the subscriptions of a plugin: its component and its Lua script.
    pub fn unsubscribe_plugin(&mut self, plugin: &PluginId) {
        self.subs.retain(
            |s| !matches!(&s.who, Subscriber::Plugin(p) | Subscriber::Lua(p) if p == plugin),
        );
    }

    /// Hands every queued event to `deliver` and empties the queues. Subscribers come in the
    /// order they subscribed; each one gets its events in the order they were published.
    pub fn drain(&mut self, deliver: &mut dyn FnMut(&Subscriber, &Event)) {
        for sub in &mut self.subs {
            while let Some(e) = sub.queue.pop_front() {
                self.stats.delivered += 1;
                deliver(&sub.who, &e);
            }
        }
    }

    /// Events waiting for a subscription.
    pub fn pending(&self, id: SubId) -> usize {
        self.subs
            .iter()
            .find(|s| s.id == id)
            .map_or(0, |s| s.queue.len())
    }

    /// Events this subscription lost from its full queue.
    pub fn dropped(&self, id: SubId) -> u64 {
        self.subs
            .iter()
            .find(|s| s.id == id)
            .map_or(0, |s| s.dropped)
    }

    pub fn subscriptions(&self) -> usize {
        self.subs.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
}

#[cfg(test)]
mod tests;
