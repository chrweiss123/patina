// SPDX-License-Identifier: GPL-3.0-or-later
//! Data channels between plugins (plugin API 2). A plugin publishes small JSON values in the
//! channels its manifest declares, always under its own name (`<plugin>.<channel>`: plugin names
//! have no dots, so no plugin can publish in another one's name). Other plugins get them in their
//! requests (`channels`), each channel only with the user's approval; a plugin always gets its
//! own. Reading needs neither the network nor a token.
//!
//! Channels live in memory only, never on disk, and go when their plugin stops. Limits: at most
//! [`MAX_DATA`] bytes of JSON per channel and one publish per channel in [`PUBLISH_WINDOW`]. A
//! command never publishes (its answer may be built from what a pane shows), so the screen cannot
//! flow into a channel.
//!
//! Plain Rust (compiled in the fuzz crate too).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::limits::RateLimit;
use super::manifest::Manifest;

/// The largest value of a channel, as JSON.
pub const MAX_DATA: usize = 16 << 10;
/// A channel takes one publish in this time.
pub const PUBLISH_WINDOW: Duration = Duration::from_secs(10);

/// What a channel holds: the data of its last publish and when that came.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelValue {
    pub data: Arc<serde_json::Value>,
    /// Unix seconds of the publish.
    pub updated: u64,
    /// The size of `data` as JSON.
    pub bytes: usize,
}

/// Channels by their full name, as a request carries them.
pub type Channels = BTreeMap<String, ChannelValue>;

/// Why a publish was not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishError {
    /// The plugin's manifest declares no channel of that name.
    Undeclared,
    /// More than [`MAX_DATA`] bytes of JSON.
    TooLarge,
    /// The channel took a publish within [`PUBLISH_WINDOW`] already.
    RateLimited,
}

/// One channel.
#[derive(Debug)]
struct Slot {
    value: Option<ChannelValue>,
    /// The board's count of publishes when this one came (tells a reader whether it is new).
    serial: u64,
    limit: RateLimit,
}

/// Every channel of the running plugins.
#[derive(Debug, Default)]
pub struct Board {
    slots: BTreeMap<String, Slot>,
    /// The serial of the value each reader (plugin, channel) got last.
    delivered: BTreeMap<(String, String), u64>,
    serial: u64,
}

/// The board, shared by the app and the host sources loading on their own threads.
pub type SharedBoard = Arc<Mutex<Board>>;

impl Board {
    /// Keeps `data` in the channel `channel` (its short name) of the plugin of `manifest`: the
    /// size of the data as JSON, or why it was not kept.
    pub fn publish(
        &mut self,
        manifest: &Manifest,
        channel: &str,
        data: serde_json::Value,
        now: Instant,
        unix: u64,
    ) -> Result<usize, PublishError> {
        let Some(def) = manifest.channels.iter().find(|def| def.name == channel) else {
            return Err(PublishError::Undeclared);
        };
        let bytes = serde_json::to_vec(&data).map_or(usize::MAX, |json| json.len());
        if bytes > MAX_DATA {
            return Err(PublishError::TooLarge);
        }
        let slot = self
            .slots
            .entry(manifest.channel_id(def))
            .or_insert_with(|| Slot {
                value: None,
                serial: 0,
                limit: RateLimit::new(1, PUBLISH_WINDOW),
            });
        if !slot.limit.allow(now) {
            return Err(PublishError::RateLimited);
        }
        self.serial += 1;
        slot.serial = self.serial;
        slot.value = Some(ChannelValue {
            data: Arc::new(data),
            updated: unix,
            bytes,
        });
        Ok(bytes)
    }

    /// The channels of `readable` (full names) that hold data, for a request to `consumer`, and
    /// how many channels of other plugins hold data it did not get before (for the action log).
    pub fn for_consumer(
        &mut self,
        consumer: &str,
        readable: &BTreeSet<String>,
    ) -> (Channels, usize) {
        let own = format!("{consumer}.");
        let mut channels = Channels::new();
        let mut new = 0;
        for id in readable {
            let Some(slot) = self.slots.get(id) else {
                continue;
            };
            let Some(value) = &slot.value else {
                continue;
            };
            channels.insert(id.clone(), value.clone());
            if id.starts_with(&own) {
                continue;
            }
            let seen = self
                .delivered
                .entry((consumer.to_owned(), id.clone()))
                .or_insert(0);
            if *seen < slot.serial {
                *seen = slot.serial;
                new += 1;
            }
        }
        (channels, new)
    }

    /// Forgets the channels of `plugin` and what it was given (it stopped, was switched off or
    /// removed, or lost the right to publish).
    pub fn clear_plugin(&mut self, plugin: &str) {
        let own = format!("{plugin}.");
        self.slots.retain(|id, _| !id.starts_with(&own));
        self.delivered
            .retain(|(consumer, id), _| consumer.as_str() != plugin && !id.starts_with(&own));
    }
}

/// The channels of `readable` (full names) for a request to `consumer`, from `board` (a lock left
/// poisoned by a panic is taken over: the board holds plain data that stays consistent).
/// `on_new` gets the number of channels of other plugins with data `consumer` did not get
/// before, when there are any (for the action log, `channel.read`).
pub fn read_for(
    board: &SharedBoard,
    consumer: &str,
    readable: &BTreeSet<String>,
    on_new: impl FnOnce(usize),
) -> Channels {
    if readable.is_empty() {
        return Channels::new();
    }
    let (channels, new) = board
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .for_consumer(consumer, readable);
    if new > 0 {
        on_new(new);
    }
    channels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::manifest;

    const FEED: &str = "api = 2\nname = \"feed\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"channel.publish\", \"channel.read\"]\nreads = [\"other.data\"]\n\n[[channel]]\nname = \"alarms\"\ndescription = \"Open alarms\"\n\n[[channel]]\nname = \"spare\"\ndescription = \"Spare\"\n";
    const OTHER: &str = "api = 2\nname = \"other\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"channel.publish\"]\n\n[[channel]]\nname = \"data\"\ndescription = \"Data\"\n";

    fn readable(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_plugin_publishes_only_its_declared_channels_under_its_own_name() {
        let feed = manifest::parse(FEED).unwrap();
        let mut board = Board::default();
        let now = Instant::now();
        let data = serde_json::json!({"count": 2});
        assert_eq!(board.publish(&feed, "alarms", data.clone(), now, 7), Ok(11));
        for undeclared in ["other", "other.data", "feed.alarms", ""] {
            assert_eq!(
                board.publish(&feed, undeclared, data.clone(), now, 7),
                Err(PublishError::Undeclared),
                "{undeclared}"
            );
        }
        let (channels, _) = board.for_consumer("x", &readable(&["feed.alarms"]));
        let value = &channels["feed.alarms"];
        assert_eq!((*value.data).clone(), data);
        assert_eq!((value.updated, value.bytes), (7, 11));
    }

    #[test]
    fn a_channel_takes_one_small_value_in_ten_seconds() {
        let feed = manifest::parse(FEED).unwrap();
        let mut board = Board::default();
        let now = Instant::now();
        // Exactly the limit (with the quotes) is fine, one byte more is not.
        let fits = serde_json::Value::String("x".repeat(MAX_DATA - 2));
        let over = serde_json::Value::String("x".repeat(MAX_DATA - 1));
        assert_eq!(
            board.publish(&feed, "alarms", over, now, 1),
            Err(PublishError::TooLarge)
        );
        assert_eq!(board.publish(&feed, "alarms", fits, now, 1), Ok(MAX_DATA));
        let small = serde_json::json!(1);
        assert_eq!(
            board.publish(
                &feed,
                "alarms",
                small.clone(),
                now + Duration::from_secs(9),
                2
            ),
            Err(PublishError::RateLimited)
        );
        // Another channel has a limit of its own.
        assert!(board.publish(&feed, "spare", small.clone(), now, 2).is_ok());
        assert!(board
            .publish(&feed, "alarms", small.clone(), now + PUBLISH_WINDOW, 3)
            .is_ok());
        let (channels, _) = board.for_consumer("x", &readable(&["feed.alarms"]));
        assert_eq!(*channels["feed.alarms"].data, small);
        assert_eq!(channels["feed.alarms"].updated, 3);
    }

    #[test]
    fn a_reader_gets_what_it_may_read_and_new_data_is_counted() {
        let feed = manifest::parse(FEED).unwrap();
        let other = manifest::parse(OTHER).unwrap();
        let mut board = Board::default();
        let now = Instant::now();
        board
            .publish(&feed, "alarms", serde_json::json!([1]), now, 1)
            .unwrap();
        board
            .publish(&other, "data", serde_json::json!("d"), now, 1)
            .unwrap();
        // Nothing beyond what it may read; a channel without data is left out.
        let (channels, new) = board.for_consumer("third", &readable(&["other.data", "x.y"]));
        assert_eq!(channels.keys().collect::<Vec<_>>(), ["other.data"]);
        assert_eq!(new, 1);
        let (_, new) = board.for_consumer("third", &readable(&["other.data"]));
        assert_eq!(new, 0, "seen before");
        // Its own channels come along and are not counted.
        let (channels, new) = board.for_consumer("feed", &readable(&["feed.alarms", "other.data"]));
        assert_eq!(channels.len(), 2);
        assert_eq!(new, 1, "only the other plugin's channel");
        let later = now + PUBLISH_WINDOW;
        board
            .publish(&other, "data", serde_json::json!("e"), later, 2)
            .unwrap();
        let (_, new) = board.for_consumer("third", &readable(&["other.data"]));
        assert_eq!(new, 1, "a new value");
        // A plugin that stops takes its channels along.
        board.clear_plugin("other");
        let (channels, new) = board.for_consumer("third", &readable(&["other.data"]));
        assert!(channels.is_empty() && new == 0);
        let (channels, _) = board.for_consumer("third", &readable(&["feed.alarms"]));
        assert_eq!(channels.len(), 1, "the others stay");
        assert!(board
            .publish(&other, "data", serde_json::json!("f"), later, 3)
            .is_ok());
        let (_, new) = board.for_consumer("third", &readable(&["other.data"]));
        assert_eq!(new, 1);
    }

    #[test]
    fn read_for_reports_only_new_data_of_other_plugins() {
        let other = manifest::parse(OTHER).unwrap();
        let board: SharedBoard = Arc::default();
        board
            .lock()
            .unwrap()
            .publish(&other, "data", serde_json::json!(1), Instant::now(), 1)
            .unwrap();
        let mut reported = Vec::new();
        let none = read_for(&board, "third", &BTreeSet::new(), |n| reported.push(n));
        assert!(none.is_empty());
        let channels = read_for(&board, "third", &readable(&["other.data"]), |n| {
            reported.push(n)
        });
        assert_eq!(channels.keys().collect::<Vec<_>>(), ["other.data"]);
        let again = read_for(&board, "third", &readable(&["other.data"]), |n| {
            reported.push(n)
        });
        assert_eq!(again.len(), 1);
        assert_eq!(reported, [1], "reported once, and not for an empty list");
    }
}
