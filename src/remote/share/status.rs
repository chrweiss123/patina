// SPDX-License-Identifier: GPL-3.0-or-later
//! The security status of each connection, as the remote access panel shows it: end to end,
//! post-quantum with the algorithms, the verified peer (fingerprint), the path (direct or the
//! relay's name), the outer layer and whether it is post-quantum, the next key update. A
//! deviation (a new key of the peer, an outer layer without post-quantum key exchange) turns it
//! red and asks the user (see `Hub::answer`).

use super::hub::{ConnId, ConnectionFacts, Deviation, Devices, Hub, Links, Outer, PathKind};
use crate::i18n::{count_text, fill, tr};

/// One connection's status, ready to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub conn: ConnId,
    pub name: String,
    /// The full fingerprint (16 groups of 4 hex digits).
    pub fingerprint: String,
    /// The algorithms, while the suite is post-quantum (every accepted suite is).
    pub post_quantum: Option<&'static str>,
    pub path: String,
    pub outer: String,
    pub outer_pq: Option<bool>,
    pub next_rekey: Option<String>,
    /// Deviations that wait for an answer (index into `Hub::questions`).
    pub questions: Vec<(usize, Deviation)>,
    pub red: bool,
}

/// The status of every connection.
pub fn statuses(hub: &Hub, links: &dyn Links, devices: &dyn Devices) -> Vec<Status> {
    links
        .connections()
        .into_iter()
        .filter_map(|conn| {
            links
                .facts(conn)
                .map(|facts| status(hub, conn, &facts, devices))
        })
        .collect()
}

pub fn status(hub: &Hub, conn: ConnId, facts: &ConnectionFacts, devices: &dyn Devices) -> Status {
    let name = devices
        .device(&facts.peer)
        .map(|device| device.name)
        .unwrap_or_else(|| facts.peer.short());
    let path = match &facts.path {
        PathKind::Direct => tr("Direct").to_owned(),
        PathKind::Relay(relay) => fill(tr("Relay “{name}”"), &[("name", relay)]),
    };
    let (outer, outer_pq) = match &facts.outer {
        Outer::None => (tr("None (direct path)").to_owned(), None),
        Outer::Tls {
            group,
            post_quantum,
        } => (
            fill(
                if *post_quantum {
                    tr("TLS 1.3, {group} (post-quantum)")
                } else {
                    tr("TLS 1.3, {group} (not post-quantum)")
                },
                &[("group", group)],
            ),
            Some(*post_quantum),
        ),
    };
    let next_rekey = facts.next_rekey.map(|left| {
        let minutes = left.as_secs().div_ceil(60);
        if minutes <= 1 {
            tr("in less than a minute").to_owned()
        } else {
            count_text(minutes as usize, "in 1 minute", "in {count} minutes")
        }
    });
    let questions: Vec<(usize, Deviation)> = hub
        .questions
        .iter()
        .enumerate()
        .filter(|(_, q)| q.conn == conn)
        .map(|(index, q)| (index, q.deviation))
        .collect();
    let post_quantum = facts
        .suite
        .is_post_quantum()
        .then(|| facts.suite.describe());
    Status {
        conn,
        name,
        fingerprint: facts.peer.to_string(),
        red: !questions.is_empty() || outer_pq == Some(false) || post_quantum.is_none(),
        post_quantum,
        path,
        outer,
        outer_pq,
        next_rekey,
        questions,
    }
}

/// The question of a deviation.
pub fn question(deviation: Deviation) -> &'static str {
    match deviation {
        Deviation::NewPeerKey => tr(
            "This device shows a new key (signed by its root key). Continue only if you expected a key change.",
        ),
        Deviation::OuterNotPq => tr(
            "The outer layer of this connection is not post-quantum (the end-to-end layer still is). Continue?",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::super::hub::fake::{facts, FakeDevices, FakeLinks};
    use super::*;
    use patina_link::{Rights, Suite, TrustLevel};

    #[test]
    fn the_status_names_everything_and_turns_red_on_a_deviation() {
        let mut links = FakeLinks::default();
        let mut devices = FakeDevices::default();
        devices.with(1, TrustLevel::Own, Rights::ALL, None);
        links.conns.insert(1, facts(1));
        let hub = Hub::default();
        let shown = statuses(&hub, &links, &devices);
        let first = &shown[0];
        assert_eq!(first.name, "dev1");
        // Every algorithm of the suite, as the session names them.
        assert_eq!(
            first.post_quantum,
            Some(Suite::MlKem1024FrodoKem1344X25519.describe())
        );
        assert_eq!(first.fingerprint.len(), 16 * 4 + 15);
        assert_eq!(first.path, "Relay “home”");
        assert_eq!(first.outer, "TLS 1.3, X25519MLKEM768 (post-quantum)");
        assert_eq!(first.next_rekey.as_deref(), Some("in 7 minutes"));
        assert!(!first.red);
        // An outer layer without post-quantum key exchange is red.
        let mut weak = facts(1);
        weak.outer = Outer::Tls {
            group: "X25519".into(),
            post_quantum: false,
        };
        weak.path = PathKind::Direct;
        let shown = status(&hub, 1, &weak, &devices);
        assert!(shown.red && shown.outer_pq == Some(false));
        assert_eq!(shown.path, "Direct");
        // An unknown peer is named by its short fingerprint.
        assert_eq!(status(&hub, 2, &facts(2), &devices).name.len(), 8 * 4 + 7);
        // The direct path has no outer layer, which is not a deviation.
        weak.outer = Outer::None;
        let shown = status(&hub, 1, &weak, &devices);
        assert!(!shown.red && shown.outer_pq.is_none(), "{shown:?}");
    }
}
