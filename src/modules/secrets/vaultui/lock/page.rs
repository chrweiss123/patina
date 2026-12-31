// SPDX-License-Identifier: GPL-3.0-or-later
//! The rules of the page "Locking & notices" (mockup 06): one row each, with a dot for its
//! kind: free (green), with warning (yellow), fixed (grey, with a lock). A value the system
//! policy holds is shown as fixed, with the policy as the reason.

use iced::widget::{container, row};
use iced::{Alignment, Element, Length};
use patina_settings::Value;

use super::{Ask, Msg};
use crate::i18n::{fill, tr};
use crate::modules::secrets::session::{QuickMode, Rule, RuleId, RuleValue, Strength};
use crate::settings_app::items;
use crate::settings_app::page::{item_row, View};
use crate::settings_pages as pages;
use crate::settings_ui::Message;
use crate::ui::{self, Hue};

/// The rules in the order of the page, and the setting each one is.
fn key_of(id: RuleId) -> Option<&'static str> {
    Some(match id {
        RuleId::ScreenLock => "secrets.lock_on_screen_lock",
        RuleId::Idle => "secrets.lock_after_minutes",
        RuleId::MaxAge => "secrets.max_unlocked_hours",
        RuleId::Notice => "secrets.lock_notice",
        RuleId::PendingExpiry => "secrets.pending_minutes",
        RuleId::QuickUnlock => "secrets.quick_unlock",
        RuleId::Suspend | RuleId::Quit | RuleId::ClipboardClear => return None,
    })
}

/// The rules this page shows (the clipboard rule is on the Secrets page).
const SHOWN: [RuleId; 8] = [
    RuleId::ScreenLock,
    RuleId::Idle,
    RuleId::Suspend,
    RuleId::Quit,
    RuleId::MaxAge,
    RuleId::Notice,
    RuleId::PendingExpiry,
    RuleId::QuickUnlock,
];

fn hue_of(strength: Strength) -> Hue {
    match strength {
        Strength::Free => Hue::Success,
        Strength::Warn => Hue::Warning,
        Strength::Fixed => Hue::Neutral,
    }
}

fn dot<'a>(strength: Strength) -> Element<'a, Message> {
    let look = ui::tokens();
    let color = hue_of(strength).tone(&look).solid;
    container(iced::widget::space::horizontal())
        .width(look.space.s)
        .height(look.space.s)
        .style(ui::boxed(color, color, 0.0, look.radius.pill))
        .into()
}

/// The three kinds as chips.
fn legend<'a>() -> Element<'a, Message> {
    let look = ui::tokens();
    row![
        ui::badge(tr("free"), Hue::Success),
        ui::badge(tr("with warning"), Hue::Warning),
        ui::badge(tr("fixed"), Hue::Neutral),
        ui::label(
            tr("A coloured dot marks the kind of each rule."),
            look.font.small,
            look.c.muted
        ),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center)
    .into()
}

/// A rule's value in words (for a row the policy holds).
pub fn value_text(value: RuleValue) -> String {
    match value {
        RuleValue::On(true) => tr("on").to_owned(),
        RuleValue::On(false) => tr("off").to_owned(),
        RuleValue::Minutes(m) => fill(tr("{count} min"), &[("count", &m.to_string())]),
        RuleValue::Hours(h) => fill(tr("{count} h"), &[("count", &h.to_string())]),
        RuleValue::Seconds(0) => tr("never").to_owned(),
        RuleValue::Seconds(s) => fill(tr("{count} s"), &[("count", &s.to_string())]),
        RuleValue::Always => tr("always").to_owned(),
        RuleValue::Quick(mode) => quick_label(mode).to_owned(),
    }
}

pub fn quick_label(mode: QuickMode) -> &'static str {
    match mode {
        QuickMode::Off => tr("Off"),
        QuickMode::Keyring => tr("Keyring"),
        QuickMode::Tpm => tr("TPM 2.0"),
    }
}

/// The title of a rule as the schema shows it (the confirm bar and "changed" use the same).
fn title<'a>(v: &View<'a>, key: &str, fallback: &str) -> String {
    v.schema
        .item(key)
        .map_or_else(|| fallback.to_owned(), |item| v.catalog.shown(&item.title))
}

fn rule_row<'a>(v: &View<'a>, rule: &Rule) -> Element<'a, Message> {
    let id = rule.id;
    let key = key_of(id);
    let name = title(v, key.unwrap_or(""), id.title());
    let body: Element<'a, Message> = if key.is_none() {
        // Sleep and quit: fixed by Patina, no switch.
        pages::setting(
            id.title().to_owned(),
            Some(tr("Fixed: the key is wiped at once, nothing can turn this off.").to_owned()),
            pages::locked_value(value_text(RuleValue::Always)),
        )
    } else if rule.held_by_policy {
        pages::setting(
            name,
            Some(pages::policy_hint()),
            pages::locked_value(value_text(rule.value)),
        )
    } else {
        match id {
            RuleId::ScreenLock => screen_lock(v, name),
            RuleId::QuickUnlock => quick_unlock(v, name),
            RuleId::MaxAge => key
                .and_then(|k| v.schema.item(k))
                .and_then(|item| {
                    item_row(
                        v,
                        item,
                        Some(tr("At most 24 h, even if nothing else locks.").to_owned()),
                    )
                })
                .unwrap_or_else(|| iced::widget::space::horizontal().into()),
            _ => key
                .and_then(|k| v.schema.item(k))
                .and_then(|item| item_row(v, item, None))
                .unwrap_or_else(|| iced::widget::space::horizontal().into()),
        }
    };
    let look = ui::tokens();
    row![
        container(dot(rule.strength)).padding([look.space.l, 0.0]),
        container(body).width(Length::Fill)
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Start)
    .into()
}

fn set(key: &'static str, value: Value) -> Message {
    Message::Item(items::Msg::Set(key, value))
}

fn screen_lock<'a>(v: &View<'a>, name: String) -> Element<'a, Message> {
    let on = v.settings.secrets.lock_on_screen_lock;
    pages::setting(
        name,
        Some(tr("Turning it off needs a warning and a confirmation.").to_owned()),
        pages::switch_with(on, |on| {
            if on {
                set("secrets.lock_on_screen_lock", Value::Bool(true))
            } else {
                Message::SecretsLock(Msg::Ask(Ask::ScreenLockOff))
            }
        }),
    )
}

fn quick_unlock<'a>(v: &View<'a>, name: String) -> Element<'a, Message> {
    let now = v.settings.secrets.quick_unlock;
    let mut options = vec![(QuickMode::Off, tr("Off").to_owned())];
    let mut notes = Vec::new();
    for mode in [QuickMode::Keyring, QuickMode::Tpm] {
        match v.lock.support.of(mode) {
            None => options.push((mode, quick_label(mode).to_owned())),
            // The one that is chosen stays visible, so the page tells what the settings hold.
            Some(why) => {
                if mode == now {
                    options.push((mode, quick_label(mode).to_owned()));
                }
                notes.push(fill(
                    tr("{mode}: not available here. {why}"),
                    &[("mode", quick_label(mode)), ("why", why.message())],
                ));
            }
        }
    }
    let control = pages::segmented_of(options, now, |mode| {
        if mode == QuickMode::Off {
            set("secrets.quick_unlock", Value::Text(mode.id().to_owned()))
        } else {
            Message::SecretsLock(Msg::Ask(Ask::Quick(mode)))
        }
    });
    let mut help = tr("Only after the idle lock. After a screen lock, sleep and restart the vault always needs the full unlock.").to_owned();
    for note in notes {
        help.push(' ');
        help.push_str(&note);
    }
    let mut parts = vec![pages::setting_stacked(name, Some(help), control)];
    // Always there, so the search finds it; it counts once quick unlock is on.
    if let Some(item) = v.schema.item("secrets.quick_unlock_minutes") {
        parts.extend(item_row(
            v,
            item,
            Some(tr("Counts only while quick unlock is on.").to_owned()),
        ));
    }
    iced::widget::column(parts).into()
}

/// The card of the rules.
pub fn group<'a>(v: &View<'a>) -> Element<'a, Message> {
    let rules = v
        .settings
        .secrets
        .effective(&crate::policy::current().secrets)
        .rules();
    let mut rows: Vec<Element<'a, Message>> = vec![legend()];
    for id in SHOWN {
        if let Some(rule) = rules.iter().find(|rule| rule.id == id) {
            rows.push(rule_row(v, rule));
        }
    }
    rows.push(crate::overlay::hint(
        tr("Patina sets the limits. A system policy (/etc/patina/policy.toml) can narrow them, never loosen them.")
            .to_owned(),
    ));
    pages::section(Some(tr("Locking and notices")), rows)
}
