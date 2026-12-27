// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation mode in the app: switching it (the header button, its shortcut, the palette),
//! the button's menu, the masking of what Patina shows and copies, and its settings rows.
//!
//! The masking itself is `present.rs`. Here it gets the names Patina knows: the `user@host`
//! of every pane's prompt, the hosts panes were opened for or run ssh to, the hosts and users
//! of the host lists and the local user name. They are gathered after every message (a few
//! string compares) and the masking is built again only when they or the settings changed.
//!
//! What is masked while the mode is on:
//! * the text of every terminal pane (also the scrollback when scrolled, and full-screen
//!   programs), in place, see `present.rs`;
//! * the pane header's `user@host`, the connection bar's title, the tab titles and the
//!   window title;
//! * every copy of terminal text: the selection (keyboard, menu, mouse selection, Select
//!   all), a block's command, output, whole block and Markdown, "Copy as Markdown", "Copy
//!   block as evidence", copied host names and the comparison report. A short notice says
//!   that the copy is masked.

use std::cell::Cell;

use iced::widget::{column, row, text};
use iced::{Element, Point, Task};

use crate::config::Settings;
use crate::evidence::redact::Category;
use crate::hosts::lists::{HostList, ListUser};
use crate::i18n::{count_text, fill, tr};
use crate::present::Masker;
use crate::present_menu;
use crate::settings_pages::{muted, row_label, switch};
use crate::settings_ui::{Change, Message as SettingsMessage};
use crate::theme::dim;
use crate::{App, Message, Win, WinKey};

/// What the masking was built from: categories, own patterns, hosts, users.
type Built = (Vec<Category>, Vec<String>, Vec<String>, Vec<String>);

/// Presentation mode while Patina runs (never saved: every start begins with it off).
#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) on: bool,
    masker: Option<Masker>,
    built: Option<Built>,
    /// The hosts and users of the host lists, read when the mode is switched on.
    listed: (Vec<String>, Vec<String>),
    /// Something was copied masked since the last message (the notice follows).
    copied: Cell<bool>,
    /// The open menu: its window and where it stands.
    pub(crate) menu: Option<(WinKey, Point)>,
}

/// `mask` with `category` ticked or not, in the order of `Category::ALL`.
pub(crate) fn ticked(mask: Vec<Category>, category: Category, on: bool) -> Vec<Category> {
    Category::ALL
        .into_iter()
        .filter(|known| {
            if *known == category {
                on
            } else {
                mask.contains(known)
            }
        })
        .collect()
}

/// The hosts and users of the host lists.
fn listed_names(lists: &[HostList]) -> (Vec<String>, Vec<String>) {
    let mut hosts = Vec::new();
    let mut users = Vec::new();
    for list in lists {
        if let ListUser::Other(user) = &list.user {
            users.push(user.clone());
        }
        for entry in &list.hosts {
            hosts.push(entry.host.clone());
            users.extend(entry.user.clone());
        }
    }
    (hosts, users)
}

/// Adds an ssh target (`host` or `user@host`) to the names.
fn push_target(target: &str, hosts: &mut Vec<String>, users: &mut Vec<String>) {
    match target.rsplit_once('@') {
        Some((user, host)) => {
            users.push(user.to_owned());
            hosts.push(host.to_owned());
        }
        None => hosts.push(target.to_owned()),
    }
}

impl App {
    /// The masking while presentation mode is on.
    pub(crate) fn present_masker(&self) -> Option<&Masker> {
        self.present.masker.as_ref().filter(|_| self.present.on)
    }

    /// `text` as Patina's own interface shows it (tab and window titles, the pane header).
    pub(crate) fn present_text(&self, text: String) -> String {
        match self.present_masker() {
            Some(masker) => masker.text(&text),
            None => text,
        }
    }

    /// `text` as a copy holds it: masked while the mode is on (a notice says so after the
    /// message).
    pub(crate) fn present_copy(&self, text: String) -> String {
        match self.present_masker() {
            Some(masker) => {
                self.present.copied.set(true);
                masker.text(&text)
            }
            None => text,
        }
    }

    /// Switches presentation mode on or off.
    pub(crate) fn present_toggle(&mut self) -> Task<Message> {
        self.present.on = !self.present.on;
        if self.present.on {
            self.present.listed = listed_names(&crate::hosts::lists::saved());
            self.present_sync();
            let mut notice = tr("Presentation mode is on: the screen and copies are masked.")
                .to_owned();
            let skipped = self.present.masker.as_ref().map_or(0, Masker::skipped);
            if skipped > 0 {
                notice.push(' ');
                notice.push_str(&skipped_text(skipped));
            }
            self.show_toast(notice);
        } else {
            self.present.masker = None;
            self.present.built = None;
            self.present.listed = Default::default();
            self.present_redraw();
            self.show_toast(tr("Presentation mode is off.").to_owned());
        }
        Task::none()
    }

    /// After every message: the notice of a masked copy, and the masking built again when
    /// the settings or the names Patina knows changed.
    pub(crate) fn present_sync(&mut self) {
        if !self.present.on {
            return;
        }
        if self.present.copied.take() {
            self.show_toast(tr("Copied masked: presentation mode is on.").to_owned());
        }
        let (hosts, users) = self.present_names();
        let built = (
            self.settings.presentation.mask.clone(),
            self.settings.recording.redact_patterns.clone(),
            hosts,
            users,
        );
        if self.present.built.as_ref() == Some(&built) {
            return;
        }
        let masker = Masker::new(&built.0, &built.1, built.2.clone(), built.3.clone());
        // Settings changed while the mode is on: unusable own patterns are said again.
        let rules_changed = self
            .present
            .built
            .as_ref()
            .is_some_and(|old| old.0 != built.0 || old.1 != built.1);
        if rules_changed && masker.skipped() > 0 {
            self.show_toast(skipped_text(masker.skipped()));
        }
        self.present.masker = Some(masker);
        self.present.built = Some(built);
        self.present_redraw();
    }

    /// Every pane is drawn again (masked or not).
    fn present_redraw(&self) {
        for win in self.windows() {
            for tab in &win.tabs {
                for (_, pane) in tab.panes.iter() {
                    pane.cache.clear();
                }
            }
        }
    }

    /// The host and user names Patina knows (sorted, no repeats).
    fn present_names(&self) -> (Vec<String>, Vec<String>) {
        let (mut hosts, mut users) = self.present.listed.clone();
        for win in self.windows() {
            for tab in &win.tabs {
                for (_, pane) in tab.panes.iter() {
                    if let Some(identity) = pane.prompt.current() {
                        users.push(identity.user.clone());
                        hosts.push(identity.host.clone());
                    }
                    for target in [pane.connected_host(), pane.host.as_deref()]
                        .into_iter()
                        .flatten()
                    {
                        push_target(target, &mut hosts, &mut users);
                    }
                }
            }
        }
        users.extend(std::env::var("USER").ok());
        for names in [&mut hosts, &mut users] {
            names.retain(|name| !name.trim().is_empty());
            names.sort();
            names.dedup();
        }
        (hosts, users)
    }

    /// Right click on the button: opens its menu (or closes it).
    pub(crate) fn present_open_menu(&mut self) -> Task<Message> {
        if self.present.menu.take().is_some() {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.tab_menu = None;
        let wide = self.tab().ring().is_some();
        let anchor = crate::titlebar::presentation_anchor(self.w.window_width, wide);
        self.present.menu = Some((self.w.key, anchor));
        crate::focus::release_text()
    }

    /// The menu as a layer over the window `win`, while it is open there.
    pub(crate) fn present_menu<'a>(&self, win: &Win, anim: f32) -> Option<Element<'a, Message>> {
        let (key, position) = self.present.menu?;
        (key == win.key).then(|| {
            present_menu::overlay(
                position,
                self.present.on,
                &self.settings.presentation.mask,
                anim,
            )
            .map(Message::PresentMenu)
        })
    }

    /// A choice in the menu: a tick changes the setting and keeps the menu open.
    pub(crate) fn present_menu_message(&mut self, message: present_menu::Message) -> Task<Message> {
        match message {
            present_menu::Message::Close => {
                self.present.menu = None;
                Task::none()
            }
            present_menu::Message::Choose(present_menu::Choice::Toggle) => self.present_toggle(),
            present_menu::Message::Choose(present_menu::Choice::Mask(category)) => {
                let on = !self.settings.presentation.mask.contains(&category);
                let settings = Change::PresentationMask(category, on).applied_to(&self.settings);
                Task::done(Message::SettingsChanged(Box::new(settings)))
            }
            present_menu::Message::Choose(present_menu::Choice::Settings) => {
                self.present.menu = None;
                self.open_settings();
                self.settings_message(SettingsMessage::Select(
                    crate::settings_ui::Category::Terminal,
                ))
            }
        }
    }
}

/// The notice that own patterns cannot be used.
fn skipped_text(count: usize) -> String {
    count_text(
        count,
        "1 own pattern cannot be used and is skipped.",
        "{count} own patterns cannot be used and are skipped.",
    )
}

/// The rows of Settings → Terminal → Presentation mode: what is masked (the own patterns are
/// the evidence log's, edited there).
pub(crate) fn settings_rows<'a>(
    settings: &'a Settings,
    keymap: &'a crate::keymap::Keymap,
) -> Vec<Element<'a, SettingsMessage>> {
    let shortcut = keymap.shortcut_label(crate::keymap::Action::TogglePresentation);
    let about = if shortcut.is_empty() {
        tr("Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar.").to_owned()
    } else {
        fill(
            tr("Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar or {key}."),
            &[("key", &shortcut)],
        )
    };
    let mut list = column![row_label(tr("Mask")), muted(about)].spacing(dim::space_s());
    for category in Category::ALL {
        let on = settings.presentation.mask.contains(&category);
        list = list.push(
            row![
                switch(on, move |on| Change::PresentationMask(category, on)),
                text(tr(category.label())).size(dim::font_ui()),
            ]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center),
        );
    }
    list = list.push(muted(
        tr("Own patterns are those of the evidence log (above). Programs in the panes still see the real text.").to_owned(),
    ));
    vec![iced::widget::container(list)
        .padding([dim::space_l(), 0.0])
        .into()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::lists::ListHost;

    #[test]
    fn ticking_keeps_the_order_of_the_categories() {
        let mask = ticked(vec![Category::Email], Category::Ip, true);
        assert_eq!(mask, vec![Category::Ip, Category::Email]);
        assert_eq!(ticked(mask, Category::Email, false), vec![Category::Ip]);
    }

    #[test]
    fn host_lists_give_hosts_and_users() {
        let lists = [HostList {
            name: "web".to_owned(),
            user: ListUser::Other("deploy".to_owned()),
            hosts: vec![
                ListHost::from_entry("web-1.example.com"),
                ListHost::from_entry("ops@web-2"),
            ],
            device_only: false,
        }];
        let (hosts, users) = listed_names(&lists);
        assert_eq!(hosts, vec!["web-1.example.com", "web-2"]);
        assert_eq!(users, vec!["deploy", "ops"]);
    }

    #[test]
    fn targets_split_at_the_last_at() {
        let (mut hosts, mut users) = (Vec::new(), Vec::new());
        push_target("me@box", &mut hosts, &mut users);
        push_target("box2", &mut hosts, &mut users);
        assert_eq!(hosts, vec!["box", "box2"]);
        assert_eq!(users, vec!["me"]);
    }
}
