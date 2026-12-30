// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Connection checks" section of the "Hosts & Broadcast" settings page (see `checks.rs`):
//! which hosts and host lists or groups are checked (opt-in, empty by default), how often, and
//! which checks run. The two text fields are applied like the page's other text fields: once
//! typing pauses, when the page is left and when the dialog closes.

use iced::{Element, Length};

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::modules::checks::engine::{
    Settings as ChecksSettings, INTERVAL_MINUTES, MAX_SCOPE_CHARS,
};
use crate::settings_pages::{
    error_hint, field, muted, section, setting, stepper, stepper_value, switch,
};
use crate::settings_ui::{Change, Message};
use crate::theme::dim;

const TEXT_FIELD_WIDTH: f32 = 220.0;
/// Width of the value of the interval stepper (before scaling).
const INTERVAL_VALUE_WIDTH: f32 = 60.0;
/// The rungs of the interval stepper, in minutes.
const INTERVAL_STEPS: [u32; 7] = [1, 2, 5, 10, 15, 30, 60];

/// A change of a `[checks]` setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChecksChange {
    Hosts(String),
    Lists(String),
    Interval(u32),
    /// A check (by key) switched on or off.
    Enabled(String, bool),
}

impl ChecksChange {
    pub fn apply(self, settings: &mut ChecksSettings) {
        match self {
            ChecksChange::Hosts(text) => settings.hosts = text,
            ChecksChange::Lists(text) => settings.lists = text,
            ChecksChange::Interval(minutes) => {
                let (_, min, max) = INTERVAL_MINUTES;
                settings.interval_minutes = minutes.clamp(min, max);
            }
            ChecksChange::Enabled(key, on) => settings.set_enabled(&key, on),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    HostsInput(String),
    ListsInput(String),
}

/// The section's typed texts that are not applied yet, and the checks it offers.
#[derive(Debug, Default)]
pub struct Page {
    hosts: Option<String>,
    hosts_edited: bool,
    lists: Option<String>,
    lists_edited: bool,
    /// `(key, label)` of the checks a switch is shown for (set when the dialog opens).
    pub available: Vec<(String, String)>,
}

/// Whether a typed value can be stored.
fn usable(text: &str) -> bool {
    text.chars().count() <= MAX_SCOPE_CHARS && !text.chars().any(crate::cleantext::is_hidden)
}

impl Page {
    /// A typed text; `true`: the page's save timer is to start.
    pub fn update(&mut self, message: Msg) -> bool {
        match message {
            Msg::HostsInput(text) => {
                self.hosts = Some(text);
                self.hosts_edited = true;
            }
            Msg::ListsInput(text) => {
                self.lists = Some(text);
                self.lists_edited = true;
            }
        }
        true
    }

    /// `settings` with the typed texts that can be stored (the page shows why the others
    /// cannot).
    pub fn flush(&mut self, mut settings: Settings) -> Settings {
        if let Some(hosts) = self.hosts.as_deref().filter(|_| self.hosts_edited) {
            if usable(hosts) {
                ChecksChange::Hosts(hosts.trim().to_owned()).apply(&mut settings.checks);
            }
        }
        if let Some(lists) = self.lists.as_deref().filter(|_| self.lists_edited) {
            if usable(lists) {
                ChecksChange::Lists(lists.trim().to_owned()).apply(&mut settings.checks);
            }
        }
        self.hosts_edited = false;
        self.lists_edited = false;
        settings
    }
}

fn change(change: ChecksChange) -> Message {
    Message::Set(Change::Checks(change))
}

fn msg(message: Msg) -> Message {
    Message::Hosts(crate::settings_hosts::Msg::Checks(message))
}

/// The steps below and above `minutes` (`None` at the ends).
fn interval_steps(minutes: u32) -> (Option<u32>, Option<u32>) {
    let down = INTERVAL_STEPS
        .iter()
        .rev()
        .find(|step| **step < minutes)
        .copied();
    let up = INTERVAL_STEPS.iter().find(|step| **step > minutes).copied();
    (down, up)
}

/// The section.
pub fn view<'a>(page: &'a Page, settings: &'a Settings) -> Element<'a, Message> {
    let checks = &settings.checks;
    let hosts = page.hosts.as_deref().unwrap_or(&checks.hosts);
    let lists = page.lists.as_deref().unwrap_or(&checks.lists);
    let mut rows = vec![muted(
        tr("Read-only commands (failed services, load, full disks, last reboot, pending updates) run over the pane's shared ssh connection, never with a login of their own, and show as a badge in the pane header. Off unless you name hosts or lists here.")
            .to_owned(),
    )];
    rows.push(setting(
        tr("Check these hosts").to_owned(),
        Some(tr("Host name patterns or tag:name, group:name, separated by commas, e.g. web-*. Empty: none.").to_owned()),
        field(
            "checks-hosts",
            tr("e.g. web-*, db01"),
            hosts,
            |text| msg(Msg::HostsInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
        ),
    ));
    if !usable(hosts) {
        rows.push(error_hint(too_long()));
    }
    rows.push(setting(
        tr("Check these host lists and groups").to_owned(),
        Some(tr("Names separated by commas. Empty: none.").to_owned()),
        field(
            "checks-lists",
            tr("e.g. ops-day"),
            lists,
            |text| msg(Msg::ListsInput(text)),
            Length::Fixed(dim::scaled(TEXT_FIELD_WIDTH)),
        ),
    ));
    if !usable(lists) {
        rows.push(error_hint(too_long()));
    }
    let minutes = checks.interval().as_secs() / 60;
    let minutes = u32::try_from(minutes).unwrap_or(INTERVAL_MINUTES.0);
    let (down, up) = interval_steps(minutes);
    rows.push(setting(
        tr("Check every").to_owned(),
        None,
        stepper(
            stepper_value(
                fill(tr("{count} min"), &[("count", &minutes.to_string())]),
                INTERVAL_VALUE_WIDTH,
            ),
            None,
            down.map(|value| change(ChecksChange::Interval(value))),
            up.map(|value| change(ChecksChange::Interval(value))),
            false,
        ),
    ));
    for (key, label) in &page.available {
        let key = key.clone();
        rows.push(setting(
            label.clone(),
            None,
            switch(checks.enabled(&key), move |on| {
                Change::Checks(ChecksChange::Enabled(key.clone(), on))
            }),
        ));
    }
    rows.push(muted(
        tr("Pending updates are read from the package cache only (e.g. apt list --upgradable, dnf -C): a check never refreshes it, installs or changes anything.")
            .to_owned(),
    ));
    section(Some(tr("Connection checks")), rows)
}

fn too_long() -> String {
    fill(
        tr("At most {count} characters, without control characters."),
        &[("count", &MAX_SCOPE_CHARS.to_string())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_texts_apply_on_flush_and_odd_ones_never() {
        let mut page = Page::default();
        let settings = Settings::default();
        assert!(page.update(Msg::HostsInput(" web-*, db01 ".into())));
        assert!(page.update(Msg::ListsInput("x".repeat(MAX_SCOPE_CHARS + 1))));
        let applied = page.flush(settings.clone());
        assert_eq!(applied.checks.hosts, "web-*, db01");
        assert_eq!(applied.checks.lists, "");
        // Not edited since: a later flush leaves a change from elsewhere alone.
        let mut elsewhere = applied.clone();
        elsewhere.checks.hosts = "other".into();
        assert_eq!(page.flush(elsewhere.clone()), elsewhere);
        // A control character is refused too.
        page.update(Msg::HostsInput("web\u{7}".into()));
        assert_eq!(page.flush(applied.clone()).checks.hosts, "web-*, db01");
    }

    #[test]
    fn the_interval_walks_its_rungs_and_checks_switch() {
        assert_eq!(interval_steps(5), (Some(2), Some(10)));
        assert_eq!(interval_steps(1), (None, Some(2)));
        assert_eq!(interval_steps(60), (Some(30), None));
        assert_eq!(interval_steps(7), (Some(5), Some(10)));
        let mut checks = ChecksSettings::default();
        ChecksChange::Interval(999).apply(&mut checks);
        assert_eq!(checks.interval_minutes, 60);
        ChecksChange::Enabled("updates".into(), false).apply(&mut checks);
        assert_eq!(checks.off, ["updates"]);
        ChecksChange::Enabled("updates".into(), true).apply(&mut checks);
        assert!(checks.off.is_empty());
    }
}
