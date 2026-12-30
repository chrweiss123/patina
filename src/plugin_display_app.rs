// SPDX-License-Identifier: GPL-3.0-or-later
//! What plugins of API 3 show, in the application (the answers are read in `plugin/display.rs`,
//! drawn by `plugin_display.rs`): notices, header elements and desktop notifications.
//!
//! * A notice needs no right (it is only shown): it appears at the bottom of the window with the
//!   plugin's title, replacing the hint shown there, for its own duration. Its button runs one
//!   of the plugin's commands (as from the palette, so only with the right `palette`) or opens
//!   one of its sidebars. At most [`NOTICES_MAX`] a minute per plugin: more are dropped.
//! * The header element belongs to the right `status`: one per plugin, in every window, until
//!   the plugin changes it, its time is up, or the plugin stops or loses the right.
//! * A desktop notification needs the right `notify` (confirmed with the others at install);
//!   it goes the way of Patina's own (`notify.rs`, `notify-send` without a shell), with the
//!   plugin's title in front, at most [`DESKTOP_MAX`] a minute per plugin. Presentation mode
//!   masks its text, as it does for Patina's own notifications.
//!
//! The limits only stop a plugin that runs amok; nothing here asks the user anything.

use std::time::{Duration, Instant};

use iced::Task;

use crate::i18n::{fill, tr};
use crate::plugin::actlog::Outcome;
use crate::plugin::display::{Click, Desktop, Header, Level, Notice};
use crate::plugin::limits::RateLimit;
use crate::plugin::Right;
use crate::plugin_display::{self, HeaderItem, Msg, ToastNotice};
use crate::toast::Toast;
use crate::{App, Message};

/// Notices per plugin: at most this many a minute.
pub(crate) const NOTICES_MAX: usize = 10;
/// Desktop notifications per plugin: at most this many a minute.
pub(crate) const DESKTOP_MAX: usize = 10;
/// Changes of the header element per plugin: at most this many a second.
const HEADER_MAX: usize = 2;
/// How long the notice of an error of a command stays.
const ERROR_SECS: u32 = 8;

/// A plugin's header element and the limits of what it shows.
#[derive(Debug)]
pub(crate) struct PluginDisplay {
    notices: RateLimit,
    desktop: RateLimit,
    header_limit: RateLimit,
    /// Its header element, and until when it stays (`None`: until it changes).
    header: Option<(Header, Option<Instant>)>,
}

impl Default for PluginDisplay {
    fn default() -> Self {
        Self {
            notices: RateLimit::new(NOTICES_MAX, Duration::from_secs(60)),
            desktop: RateLimit::new(DESKTOP_MAX, Duration::from_secs(60)),
            header_limit: RateLimit::new(HEADER_MAX, Duration::from_secs(1)),
            header: None,
        }
    }
}

impl App {
    /// Shows a notice of plugin `name` (API 3) at the bottom of the window.
    pub(crate) fn plugin_notice(&mut self, name: &str, notice: Notice) {
        let now = Instant::now();
        let Some(plugin) = self.plugins.find_running_mut(name) else {
            return;
        };
        if !plugin.display.notices.allow(now) {
            log::info!("plugins: a notice of {name} was dropped (too many)");
            return;
        }
        let title = plugin.title().to_owned();
        self.show_plugin_toast(
            name,
            title,
            notice.text,
            notice.level,
            notice.secs,
            notice.action,
        );
    }

    /// The error of a command of an API 3 plugin, as an error notice (not counted against its
    /// notices: Patina shows it, not the plugin).
    pub(crate) fn plugin_error_notice(&mut self, name: &str, title: &str, error: &str) {
        self.show_plugin_toast(
            name,
            title.to_owned(),
            error.to_owned(),
            Level::Error,
            ERROR_SECS,
            None,
        );
    }

    fn show_plugin_toast(
        &mut self,
        name: &str,
        title: String,
        text: String,
        level: Level,
        secs: u32,
        action: Option<(String, Click)>,
    ) {
        self.w.toast = Some(Toast {
            text,
            until: Instant::now() + Duration::from_secs(u64::from(secs)),
            action: None,
            plugin: Some(Box::new(ToastNotice {
                plugin: name.to_owned(),
                title,
                level,
                action,
            })),
        });
    }

    /// Sets or takes away the header element of plugin `name` (API 3, right `status`).
    pub(crate) fn plugin_header(&mut self, name: &str, header: Option<Header>) {
        let now = Instant::now();
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may(Right::Status))
        else {
            self.plugins
                .record(name, Right::Status, None, Outcome::Refused);
            return;
        };
        if !plugin.display.header_limit.allow(now) {
            self.plugins
                .record(name, Right::Status, None, Outcome::RateLimited);
            return;
        }
        plugin.display.header = header.map(|header| {
            let until = header
                .secs
                .map(|secs| now + Duration::from_secs(u64::from(secs)));
            (header, until)
        });
        self.plugins.record(name, Right::Status, None, Outcome::Ok);
        self.sync_plugin_items(now);
    }

    /// Sends a desktop notification for plugin `name` (API 3, right `notify`).
    pub(crate) fn plugin_notify(&mut self, name: &str, desktop: Desktop) {
        let Some(plugin) = self
            .plugins
            .find_mut(name)
            .filter(|plugin| plugin.may(Right::Notify))
        else {
            self.plugins
                .record(name, Right::Notify, None, Outcome::Refused);
            return;
        };
        if !plugin.display.desktop.allow(Instant::now()) {
            self.plugins
                .record(name, Right::Notify, None, Outcome::RateLimited);
            return;
        }
        // The plugin is named: it cannot pass its notification off as Patina's.
        let summary = format!(
            "{}: {}",
            crate::notify::clean(plugin.title(), crate::plugin::display::MAX_NOTIFY_TITLE),
            desktop.title
        );
        // Presentation mode: the desktop shows it on the shared screen too.
        let notification = crate::notify::Notification {
            summary: self.present_text(summary),
            // Masked before it is cut, so a cut name is still found.
            body: crate::cleantext::ellipsize(
                &self.present_text(desktop.body),
                crate::plugin::display::MAX_NOTIFY_BODY,
            )
            .0,
        };
        self.notifier
            .send(crate::notify::notify_argv(&notification));
        self.plugins.record(name, Right::Notify, None, Outcome::Ok);
    }

    /// The header elements that are over or no longer allowed go; every window gets the ones
    /// that stay, in the order of the plugins.
    pub(crate) fn sync_plugin_items(&mut self, now: Instant) {
        let mut items = Vec::new();
        for plugin in &mut self.plugins.list {
            let allowed = plugin.may(Right::Status);
            let display = &mut plugin.display;
            if !allowed
                || display
                    .header
                    .as_ref()
                    .is_some_and(|(_, until)| until.is_some_and(|at| at <= now))
            {
                display.header = None;
            }
            let Some((header, _)) = &plugin.display.header else {
                continue;
            };
            let named = fill(tr("Plugin: {plugin}"), &[("plugin", plugin.title())]);
            let detail = header.tip.as_deref().unwrap_or(&header.text);
            let tip_chars = if header.tip.is_some() {
                crate::plugin::display::MAX_TIP_CHARS
            } else {
                crate::plugin::display::MAX_HEADER_CHARS
            };
            items.push(HeaderItem {
                plugin: plugin.name().to_owned(),
                text: header.text.clone(),
                text_chars: plugin_display::ITEM_CHARS,
                icon: header.icon.and_then(plugin_display::glyph),
                tone: header.tone,
                tip: if detail.is_empty() {
                    named
                } else {
                    format!("{named}\n{detail}")
                },
                tip_chars,
                clickable: header.click.is_some(),
                counters: header.counters.clone(),
                color: None,
            });
        }
        // API 4: the entries of plugins with `status.bar` the user has not hidden.
        let hidden = &self.settings.meter.hidden_plugins;
        for plugin in &self.plugins.list {
            if plugin.installed.manifest.api < 4
                || !plugin.may(Right::StatusBar)
                || hidden.iter().any(|name| name == plugin.name())
            {
                continue;
            }
            let named = fill(tr("Plugin: {plugin}"), &[("plugin", plugin.title())]);
            for entry in &plugin.ext.status_bar {
                let detail = entry.tip.as_deref().unwrap_or(&entry.text);
                items.push(HeaderItem {
                    plugin: plugin.name().to_owned(),
                    text: entry.text.clone(),
                    text_chars: crate::plugin::extend::MAX_STATUS_CHARS,
                    icon: None,
                    tone: entry.tone,
                    tip: format!("{named}\n{detail}"),
                    tip_chars: crate::plugin::display::MAX_TIP_CHARS,
                    clickable: false,
                    counters: Vec::new(),
                    // API 5: a colour of its own wins over the level's.
                    color: entry.color,
                });
            }
        }
        for win in self.windows_mut() {
            if win.plugin_items != items {
                win.plugin_items = items.clone();
            }
        }
        self.sync_plugin_keys();
    }

    pub(crate) fn plugin_display_message(&mut self, message: Msg) -> Task<Message> {
        match message {
            Msg::NoticeAction => {
                let Some(notice) = self.w.toast.take().and_then(|toast| toast.plugin) else {
                    return Task::none();
                };
                match notice.action {
                    Some((_, click)) => self.plugin_click(&notice.plugin, click),
                    None => Task::none(),
                }
            }
            Msg::HeaderClick(name) => {
                let click = self
                    .plugins
                    .find(&name)
                    .filter(|plugin| plugin.may(Right::Status))
                    .and_then(|plugin| plugin.display.header.as_ref())
                    .and_then(|(header, _)| header.click.clone());
                match click {
                    Some(click) => self.plugin_click(&name, click),
                    None => Task::none(),
                }
            }
        }
    }

    /// What a click on a plugin's notice button or header element does.
    fn plugin_click(&mut self, name: &str, click: Click) -> Task<Message> {
        match click {
            // As from the palette: the right and a command of the manifest are checked there.
            Click::Command(command) => self.run_plugin_command(name, &command),
            Click::Panel(panel) => self.open_plugin_panel(name, &panel),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use crate::plugin::actlog::Outcome;
    use crate::plugin::display::{Click, Level, Tone};
    use crate::plugin::{fixtures, CallError, Caller, Right};
    use crate::plugin_app::{Kind, Msg as PluginMsg, Plugins};
    use crate::plugin_display::Msg;
    use crate::{App, Message};

    const MANIFEST: &str = "api = 3\nname = \"alarms\"\ntitle = \"Alarms\"\nversion = \"1\"\nauthor = \"a\"\ndescription = \"d\"\nrights = [\"palette\", \"status\", \"notify\"]\n\n[[command]]\nid = \"show\"\ntitle = \"Show alarms\"\n";

    /// Answers nothing (the calls of these tests are never run).
    struct Silent;

    impl Caller for Silent {
        fn call(&self, _: &str, _: Vec<u8>, _: Duration) -> Result<Vec<u8>, CallError> {
            Err(CallError::Stopped)
        }
    }

    fn plugin_app_with(manifest: &str) -> App {
        let mut app = crate::test_env::app();
        app.plugins = Plugins::with(vec![fixtures::installed_from(manifest)], Arc::new(Silent));
        app
    }

    /// The plugin `name` answers `json` to a call of `kind`.
    fn answer(app: &mut App, name: &str, kind: Kind, json: &str) {
        let _ = app.update(Message::Plugin(PluginMsg::Reply {
            plugin: name.to_owned(),
            load: app.plugins.generation,
            kind,
            pane: None,
            result: Ok(json.as_bytes().to_vec()),
        }));
    }

    /// Whether the command `show` of `alarms` is running (a second start is refused as busy).
    fn running(app: &mut App) -> bool {
        app.w.toast = None;
        let _ = app.run_plugin_command("alarms", "show");
        app.w
            .toast
            .as_ref()
            .is_some_and(|toast| toast.text.contains("still busy"))
    }

    fn revoke(app: &mut App, name: &str, right: Right) {
        app.plugins
            .find_mut(name)
            .expect("installed")
            .installed
            .grants
            .rights
            .remove(&right);
    }

    #[test]
    fn notices_show_with_the_plugin_name_and_are_limited() {
        let mut app = plugin_app_with(MANIFEST);
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"notice":{"text":"3 new alarms","level":"warning","secs":30,"action":{"label":"Show","command":"show"}}}]}"#,
        );
        let toast = app.w.toast.clone().expect("shown");
        assert_eq!(toast.text, "3 new alarms");
        let notice = toast.plugin.expect("a plugin notice");
        assert_eq!(notice.title, "Alarms");
        assert_eq!(notice.level, Level::Warning);
        assert_eq!(
            notice.action,
            Some(("Show".into(), Click::Command("show".into())))
        );
        assert!(toast.until > std::time::Instant::now() + std::time::Duration::from_secs(20));
        for _ in 0..super::NOTICES_MAX + 5 {
            app.w.toast = None;
            answer(
                &mut app,
                "alarms",
                Kind::Status,
                r#"{"actions":[{"notice":{"text":"again"}}]}"#,
            );
        }
        assert!(app.w.toast.is_none(), "dropped after the limit");
    }

    #[test]
    fn the_notice_button_runs_the_plugin_command() {
        let mut app = plugin_app_with(MANIFEST);
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"notice":{"text":"x","action":{"label":"Show","command":"show"}}}]}"#,
        );
        let _ = app.plugin_display_message(Msg::NoticeAction);
        assert!(app.w.toast.is_none(), "dismissed");
        assert!(running(&mut app), "the command runs");
        // A sidebar goes to the sidebars (`plugin_panel_app.rs`): this manifest declares none.
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"notice":{"text":"x","action":{"label":"Open","panel":"list"}}}]}"#,
        );
        let _ = app.plugin_display_message(Msg::NoticeAction);
        assert!(app
            .w
            .toast
            .as_ref()
            .unwrap()
            .text
            .contains("cannot show this sidebar"));
    }

    #[test]
    fn header_elements_show_change_expire_and_go_with_the_right() {
        let mut app = plugin_app_with(MANIFEST);
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"header":{"text":"2 alarms","icon":"bell","level":"error","tip":"Open: 2","click":{"command":"show"}}}]}"#,
        );
        let item = app.w.plugin_items.first().cloned().expect("shown");
        assert_eq!(item.plugin, "alarms");
        assert_eq!(item.icon, Some(crate::icons::Glyph::Bell));
        assert_eq!(item.tone, Tone::Error);
        assert!(item.tip.starts_with("Plugin: Alarms") && item.tip.ends_with("Open: 2"));
        assert!(item.clickable);
        let _ = app.plugin_display_message(Msg::HeaderClick("alarms".into()));
        assert!(running(&mut app), "the click runs the command");
        // It stays until it changes; with secs it goes when they are over. (HEADER_MAX changes
        // a second: a pause after every second answer.)
        let later = std::time::Instant::now() + std::time::Duration::from_secs(3600);
        app.sync_plugin_items(later);
        assert_eq!(app.w.plugin_items.len(), 1, "no time limit");
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"header":{"text":"ok","level":"ok","secs":5}}]}"#,
        );
        assert_eq!(app.w.plugin_items[0].text, "ok");
        app.sync_plugin_items(later);
        assert!(app.w.plugin_items.is_empty(), "over");
        // Taken away by the plugin, or with the right.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"header":{"text":"x"}}]}"#,
        );
        assert_eq!(app.w.plugin_items.len(), 1);
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"header":null}]}"#,
        );
        assert!(app.w.plugin_items.is_empty(), "taken away");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        answer(
            &mut app,
            "alarms",
            Kind::Status,
            r#"{"actions":[{"header":{"text":"x"}}]}"#,
        );
        revoke(&mut app, "alarms", Right::Status);
        app.sync_plugin_items(std::time::Instant::now());
        assert!(app.w.plugin_items.is_empty(), "the right went");
    }

    #[test]
    fn desktop_notifications_name_the_plugin_and_need_the_right() {
        let mut app = plugin_app_with(MANIFEST);
        let recorder = crate::notify::tests::Recorder::default();
        app.notifier = std::sync::Arc::new(recorder.clone());
        answer(
            &mut app,
            "alarms",
            Kind::Refresh,
            r#"{"actions":[{"notify":{"title":"Alarm","body":"Rack 4 is hot"}}]}"#,
        );
        let sent = recorder.sent();
        assert_eq!(sent.len(), 1);
        let argv: Vec<String> = sent[0]
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let texts = &argv[argv.iter().position(|arg| arg == "--").unwrap() + 1..];
        assert_eq!(texts, ["Alarms: Alarm", "Rack 4 is hot"]);
        for _ in 0..super::DESKTOP_MAX + 3 {
            answer(
                &mut app,
                "alarms",
                Kind::Refresh,
                r#"{"actions":[{"notify":{"title":"Alarm"}}]}"#,
            );
        }
        assert_eq!(recorder.sent().len(), super::DESKTOP_MAX, "limited");
        assert!(fixtures::outcomes(&app, Right::Notify).contains(&Outcome::RateLimited));
        // Without the right: nothing.
        revoke(&mut app, "alarms", Right::Notify);
        let before = recorder.sent().len();
        answer(
            &mut app,
            "alarms",
            Kind::Refresh,
            r#"{"actions":[{"notify":{"title":"Alarm"}}]}"#,
        );
        assert_eq!(recorder.sent().len(), before);
        assert_eq!(
            fixtures::outcomes(&app, Right::Notify).last(),
            Some(&Outcome::Refused)
        );
    }

    #[test]
    fn command_errors_of_api_3_plugins_are_error_notices() {
        let mut app = plugin_app_with(MANIFEST);
        answer(
            &mut app,
            "alarms",
            Kind::Command,
            r#"{"error":"server down"}"#,
        );
        let toast = app.w.toast.clone().expect("shown");
        assert_eq!(toast.text, "server down");
        assert_eq!(toast.plugin.expect("a plugin notice").level, Level::Error);
    }

    #[test]
    fn presentation_mode_masks_before_it_cuts() {
        // A known alias right at the limit of a text: cut first, "bas…" was no longer found.
        let mut app = plugin_app_with(MANIFEST);
        let recorder = crate::notify::tests::Recorder::default();
        app.notifier = std::sync::Arc::new(recorder.clone());
        app.settings.presentation.mask =
            crate::modules::case::evidence::redact::Category::ALL.to_vec();
        let _ = app.present_toggle();
        app.present_know(&["bastion"], &[]);
        let at = |n: usize| format!("{} bastion", "x".repeat(n));
        let notice = serde_json::json!({"actions": [
            {"notice": {"text": at(crate::plugin::display::MAX_NOTICE_CHARS - 5)}},
            {"header": {"text": at(crate::plugin::display::MAX_HEADER_CHARS - 5)}},
            {"notify": {"title": "Alarm", "body": at(crate::plugin::display::MAX_NOTIFY_BODY - 5)}},
        ]});
        answer(&mut app, "alarms", Kind::Status, &notice.to_string());
        app.present_view_begin();
        crate::present_view::start_recording();
        let toast = app.w.toast.clone().expect("shown");
        let _: iced::Element<'_, u8> =
            crate::plugin_display::toast_view(&toast, toast.plugin.as_deref().unwrap(), 0, 1);
        let item = app.w.plugin_items.first().cloned().expect("shown");
        let _: iced::Element<'_, u8> = crate::plugin_display::item_view(&item, 0);
        let mut shown = crate::present_view::take_shown();
        // The tooltip of a header element with a tip of its own.
        let tip = serde_json::json!({"actions": [{"header": {"text": "2", "tip": at(crate::plugin::display::MAX_TIP_CHARS - 5)}}]});
        answer(&mut app, "alarms", Kind::Status, &tip.to_string());
        crate::present_view::start_recording();
        let item = app.w.plugin_items.first().cloned().expect("shown");
        let _: iced::Element<'_, u8> = crate::plugin_display::item_view(&item, 0);
        shown.extend(crate::present_view::take_shown());
        crate::present_view::set(None);
        for sent in recorder.sent() {
            shown.extend(sent.iter().map(|arg| arg.to_string_lossy().into_owned()));
        }
        assert!(shown.iter().any(|text| text.contains("xxx")), "{shown:?}");
        assert!(shown.iter().all(|text| !text.contains("bas")), "{shown:?}");
    }
}
