// SPDX-License-Identifier: GPL-3.0-or-later
//! The `[sharing]` settings and the "Sharing" section of the "Remote access" settings page.
//!
//! ```toml
//! [sharing]
//! hint_hosts = "prod-*, *.corp.example"  # sharing a pane of such a host shows a hint
//! hint_vpn = true                         # … and of a pane with a VPN
//! guest_minutes = 60                      # how long a one-time code and its guest last
//! idle_minutes = 15                       # guests stop watching after this long without typing
//! outer_pq_only = true                    # end connections whose outer layer is not post-quantum
//! ```

use iced::{Element, Length};

use crate::config::Settings;
use crate::i18n::{count_text, tr};
use crate::settings_pages::{
    field, locked_switch, section, setting, stepper, stepper_value, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::dim;

/// Smallest, default and largest time of a guest (minutes).
pub const GUEST_MINUTES: (u32, u32, u32) = (5, 60, 480);
/// Smallest, default and largest idle time before guests end (minutes).
pub const IDLE_MINUTES: (u32, u32, u32) = (1, 15, 240);
/// Steps of the two times.
const STEP: u32 = 5;
/// Longest pattern list (characters).
pub const MAX_HINT_HOSTS: usize = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareSettings {
    /// Host patterns as for live hosts (`guard::is_live`); empty: none.
    pub hint_hosts: String,
    pub hint_vpn: bool,
    pub guest_minutes: u32,
    pub idle_minutes: u32,
    pub outer_pq_only: bool,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self {
            hint_hosts: String::new(),
            hint_vpn: true,
            guest_minutes: GUEST_MINUTES.1,
            idle_minutes: IDLE_MINUTES.1,
            // Security first: the inner layer is post-quantum anyway, the outer one hides metadata.
            outer_pq_only: true,
        }
    }
}

impl ShareSettings {
    /// Every value within its limits.
    pub fn clamped(mut self) -> Self {
        self.guest_minutes = self.guest_minutes.clamp(GUEST_MINUTES.0, GUEST_MINUTES.2);
        self.idle_minutes = self.idle_minutes.clamp(IDLE_MINUTES.0, IDLE_MINUTES.2);
        self.hint_hosts = crate::cleantext::one_line(&self.hint_hosts)
            .chars()
            .take(MAX_HINT_HOSTS)
            .collect();
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    HintHosts(String),
    HintVpn(bool),
    GuestMinutes(u32),
    IdleMinutes(u32),
    OuterPqOnly(bool),
}

/// The page's state: the pattern field while it is typed in.
#[derive(Clone, Debug, Default)]
pub struct State {
    hint_hosts: Option<String>,
}

const HINT_FIELD: &str = "sharing-hint-hosts";

impl State {
    /// A change; the settings to apply, if any. The pattern field applies when it is left
    /// (see [`State::flush`]) or with Enter.
    pub fn update(&mut self, msg: Msg, current: &Settings) -> Option<Settings> {
        let mut next = self.flush(current).unwrap_or_else(|| current.clone());
        let sharing = &mut next.sharing;
        match msg {
            Msg::HintHosts(text) => {
                self.hint_hosts = Some(text);
                return (next != *current).then_some(next);
            }
            Msg::HintVpn(on) => sharing.hint_vpn = on,
            Msg::GuestMinutes(minutes) => sharing.guest_minutes = minutes,
            Msg::IdleMinutes(minutes) => sharing.idle_minutes = minutes,
            Msg::OuterPqOnly(on) => sharing.outer_pq_only = on,
        }
        next.sharing = next.sharing.clone().clamped();
        (next != *current).then_some(next)
    }

    /// The typed patterns, applied.
    pub fn flush(&mut self, current: &Settings) -> Option<Settings> {
        let text = self.hint_hosts.take()?;
        let mut next = current.clone();
        next.sharing.hint_hosts = text;
        next.sharing = next.sharing.clone().clamped();
        (next != *current).then_some(next)
    }
}

/// The "Sharing" section (on the "Remote access" page).
pub fn sharing_section<'a>(state: &'a State, settings: &'a Settings) -> Element<'a, Message> {
    let policy = crate::policy::current();
    let rules = &policy.sharing;
    let s = &settings.sharing;
    let msg = |m: Msg| Message::Sharing(m);
    let minutes = |value: u32| count_text(value as usize, "1 minute", "{count} minutes");
    let step = |value: u32, range: (u32, u32, u32), make: fn(u32) -> Msg| {
        stepper(
            stepper_value(minutes(value), 110.0),
            None,
            (value > range.0).then(|| msg(make(value.saturating_sub(STEP).max(range.0)))),
            (value < range.2).then(|| msg(make((value + STEP).min(range.2)))),
            false,
        )
    };
    let mut rows = Vec::new();
    if !rules.sharing {
        rows.push(setting(
            tr("Sharing panes").to_owned(),
            Some(tr("The system policy does not allow sharing panes.").to_owned()),
            locked_switch(false),
        ));
    }
    rows.push(setting(
        tr("Hint for these hosts").to_owned(),
        Some(tr("Sharing a pane connected to a matching host shows a hint first (patterns as for live hosts, separated by commas).").to_owned()),
        field(
            HINT_FIELD,
            "prod-*",
            state.hint_hosts.as_deref().unwrap_or(&s.hint_hosts),
            move |t| msg(Msg::HintHosts(t)),
            Length::Fixed(dim::scaled(240.0)),
        ),
    ));
    rows.push(setting(
        tr("Hint for panes with a VPN").to_owned(),
        None,
        switch_with(s.hint_vpn, move |on| msg(Msg::HintVpn(on))),
    ));
    rows.push(setting(
        tr("Guests may watch for").to_owned(),
        Some(tr("A one-time code and the guest's access end after this time.").to_owned()),
        step(s.guest_minutes, GUEST_MINUTES, Msg::GuestMinutes),
    ));
    rows.push(setting(
        tr("Guests stop watching after").to_owned(),
        Some(tr("Without typing in Patina for this long; locking the screen ends their access at once.").to_owned()),
        step(s.idle_minutes, IDLE_MINUTES, Msg::IdleMinutes),
    ));
    rows.push(setting(
        tr("Outer layer post-quantum only").to_owned(),
        Some(
            tr("Refuses relays whose TLS has no post-quantum key exchange (the access key is never sent to them) and ends such connections instead of asking.")
                .to_owned(),
        ),
        if rules.outer_pq_only {
            locked_switch(true)
        } else {
            switch_with(s.outer_pq_only, move |on| msg(Msg::OuterPqOnly(on)))
        },
    ));
    section(Some(tr("Sharing")), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_apply_within_limits_and_the_field_on_flush() {
        let current = Settings::default();
        let mut state = State::default();
        let next = state.update(Msg::GuestMinutes(10_000), &current).unwrap();
        assert_eq!(next.sharing.guest_minutes, GUEST_MINUTES.2);
        assert_eq!(
            state.update(Msg::HintHosts("prod-*".into()), &current),
            None
        );
        let flushed = state.flush(&current).unwrap();
        assert_eq!(flushed.sharing.hint_hosts, "prod-*");
        assert_eq!(state.flush(&current), None);
        assert!(current.sharing.outer_pq_only, "on by default");
        let next = state.update(Msg::OuterPqOnly(false), &current).unwrap();
        assert!(!next.sharing.outer_pq_only);
    }
}
