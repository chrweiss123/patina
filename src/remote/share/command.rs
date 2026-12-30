// SPDX-License-Identifier: GPL-3.0-or-later
//! The messages of live sharing and its palette entries (apart from `app.rs`, so the modules
//! that name them build without the application, as in the fuzz crate).

use patina_link::Fingerprint;

use super::hub::ConnId;
use crate::session::PaneId;

/// Messages of live sharing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Tick,
    /// "Share pane…" for this pane (the menu), or for the focused one (`None`: the palette).
    Open(Option<PaneId>),
    Choose(Fingerprint, bool),
    Guest(bool),
    Start,
    CancelForm,
    CopyCode(u32, u64),
    /// The digits of a guest's pairing: they match (or not).
    ConfirmInvite(u64, bool),
    CancelInvite(u32, u64),
    Typing(u32, ConnId, bool),
    Remove(u32, ConnId),
    End(u32),
    /// "End sharing" in the bar of a shared pane.
    EndPane(PaneId),
    Accept(usize),
    Decline(usize),
    /// "Leave" for the watched pane in this tab pane.
    Leave(PaneId),
    Answer(usize, bool),
    EmergencyStop,
    ShowPanel,
}

/// The palette's entries of live sharing (only while the policy allows sharing; the
/// emergency stop always).
pub fn palette_entries() -> Vec<(&'static str, &'static str, Msg)> {
    let mut out = Vec::new();
    if crate::remote::share::policy::SharePolicy::current().sharing {
        out.push(("share:pane", "Share pane…", Msg::Open(None)));
    }
    out.push(("remote:panel", "Show remote access", Msg::ShowPanel));
    out.push((
        "remote:stop",
        "Emergency stop: end all remote connections and shares",
        Msg::EmergencyStop,
    ));
    out
}
