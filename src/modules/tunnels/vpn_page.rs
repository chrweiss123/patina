// SPDX-License-Identifier: GPL-3.0-or-later
//! The "VPN" page of the settings dialog: import a WireGuard `.conf` file as a profile, see the
//! profiles, remove one. The profiles and their keys are the application's (`vpn_app.rs`): the
//! page shows what it is given ([`State::show`]) and hands imports and removals over
//! ([`Request`]). It never shows a key or an endpoint (presentation mode, screen sharing).

use std::path::PathBuf;

use crate::present_view::text;
use iced::widget::{column, row};
use iced::{Alignment, Element, Length};

use crate::i18n::{count_text, fill, tr};
use crate::settings_pages::{
    button_of, confirm_row, error_hint, field_button, muted, note_hint, page, path_row, section,
    setting,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};
use crate::vpn::Profile;

/// The id of the path field (keyboard focus).
pub const PATH_FIELD: &str = "vpn-import-path";

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Import the `.conf` file at this path (keys into the keyring, the profile into `vpn.toml`).
    Import(PathBuf),
    /// Remove the profile with this name and its keys.
    Remove(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Path(String),
    Import,
    AskRemove(String),
    Cancel,
    Confirmed,
}

/// A profile as the page lists it: no keys, no endpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub detail: String,
    /// The system policy refuses it (it cannot start).
    pub refused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub path: String,
    pub rows: Vec<Row>,
    /// The outcome of the last import or removal; `true`: an error.
    pub result: Option<(String, bool)>,
    pub confirm: Option<String>,
    /// An import is under way (the keyring may be asking).
    pub busy: bool,
    /// Why no pane can have a VPN on this system or under the policy (the application fills
    /// this in).
    pub blocked: Option<String>,
}

/// "1 peer · 2 networks · DNS".
pub fn detail(profile: &Profile) -> String {
    let peers = count_text(profile.peers.len(), "1 peer", "{count} peers");
    let routes = profile.routes();
    let everything = routes.iter().any(|net| net.prefix == 0);
    let networks = if everything {
        tr("all traffic").to_owned()
    } else {
        count_text(routes.len(), "1 network", "{count} networks")
    };
    let mut parts = vec![peers, networks];
    if !profile.dns.is_empty() {
        parts.push(tr("own DNS").to_owned());
    }
    parts.join(" · ")
}

impl State {
    /// The application's profiles (when the page opens, after an import or removal).
    pub fn show(&mut self, profiles: &[Profile]) {
        let policy = crate::policy::current();
        self.rows = profiles
            .iter()
            .map(|profile| Row {
                name: profile.name.clone(),
                detail: detail(profile),
                refused: crate::vpn::allowed::check(policy, "vpn.start", profile).is_err(),
            })
            .collect();
        if let Some(name) = &self.confirm {
            if !self.rows.iter().any(|row| row.name == *name) {
                self.confirm = None;
            }
        }
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Path(path) => {
                self.path = path;
                None
            }
            Msg::Import => {
                let path = self.path.trim();
                if path.is_empty() || self.busy {
                    return None;
                }
                let path = match path.strip_prefix("~/") {
                    Some(rest) => std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .map(|home| home.join(rest))?,
                    None => PathBuf::from(path),
                };
                self.busy = true;
                self.result = None;
                Some(Request::Import(path))
            }
            Msg::AskRemove(name) => {
                self.confirm = Some(name);
                None
            }
            Msg::Cancel => {
                self.confirm = None;
                None
            }
            Msg::Confirmed => self.confirm.take().map(Request::Remove),
        }
    }

    /// The application finished an import or removal.
    pub fn finished(&mut self, text: String, error: bool) {
        self.busy = false;
        self.result = Some((text, error));
        if !error {
            self.path.clear();
        }
    }
}

pub fn view(state: &State) -> Element<'_, Message> {
    let mut intro = vec![muted(
        tr("A VPN profile gives one pane its own WireGuard tunnel: the shell of that pane reaches the network only through it. Right-click a pane and choose “VPN for this pane…”.")
            .to_owned(),
    )];
    if let Some(why) = &state.blocked {
        intro.push(error_hint(why.clone()));
    }
    let import_button = field_button(
        if state.busy {
            tr("Importing…")
        } else {
            tr("Import")
        },
        ButtonKind::Primary,
        (!state.busy && !state.path.trim().is_empty() && state.blocked.is_none())
            .then_some(Message::Vpn(Msg::Import)),
    );
    let mut import = vec![
        setting(
            tr("Import a WireGuard file").to_owned(),
            Some(
                tr("The path of a .conf file. Its keys go into the keyring, the rest into vpn.toml; commands in it (PostUp …) are never run.")
                    .to_owned(),
            ),
            row![].into(),
        ),
        path_row(
            PATH_FIELD,
            "~/office.conf",
            &state.path,
            |path| Message::Vpn(Msg::Path(path)),
            Some(Message::Vpn(Msg::Import)),
            import_button,
        ),
    ];
    match &state.result {
        Some((text, true)) => import.push(error_hint(text.clone())),
        Some((text, false)) => import.push(muted(text.clone())),
        None => {}
    }
    let mut list: Vec<Element<'_, Message>> = Vec::new();
    if state.rows.is_empty() {
        list.push(muted(tr("No VPN profiles yet.").to_owned()));
    }
    for profile in &state.rows {
        if state.confirm.as_deref() == Some(profile.name.as_str()) {
            list.push(confirm_row(
                &fill(
                    tr("Remove the profile “{name}” and its keys?"),
                    &[("name", &profile.name)],
                ),
                Message::Vpn(Msg::Cancel),
                tr("Remove"),
                Message::Vpn(Msg::Confirmed),
            ));
            continue;
        }
        let mut detail = profile.detail.clone();
        if profile.refused {
            detail = format!("{detail} · {}", tr("not allowed by the system policy"));
        }
        // Not a `setting` row: a profile's name is the user's, never a search entry.
        list.push(
            row![
                column![
                    text(profile.name.clone()).size(dim::font_ui()),
                    crate::overlay::hint(detail)
                ]
                .spacing(dim::space_xxs())
                .width(Length::Fill),
                button_of(
                    tr("Remove"),
                    ButtonKind::Secondary,
                    Some(Message::Vpn(Msg::AskRemove(profile.name.clone()))),
                ),
            ]
            .spacing(dim::space_xl())
            .align_y(Alignment::Center)
            .padding([dim::space_m(), 0.0])
            .into(),
        );
    }
    let notes = vec![note_hint(
        tr("Keys are not part of an export: after an import on another computer, import the .conf file there again.")
            .to_owned(),
    )];
    page(vec![
        section(Some(tr("How it works")), intro),
        section(Some(tr("Import")), import),
        section(Some(tr("Profiles")), list),
        section(Some(tr("Notes")), notes),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_lists_profiles_without_endpoints_and_asks_before_removing() {
        let profile = crate::vpn::file::tests::sample();
        let mut state = State::default();
        state.show(std::slice::from_ref(&profile));
        assert_eq!(state.rows[0].name, "office");
        assert_eq!(state.rows[0].detail, "1 peer · all traffic · own DNS");
        assert!(!state.rows[0].detail.contains("example.com"));
        assert_eq!(state.update(Msg::AskRemove("office".into())), None);
        let _ = view(&state);
        assert_eq!(
            state.update(Msg::Confirmed),
            Some(Request::Remove("office".into()))
        );
        assert_eq!(state.update(Msg::Import), None);
        state.update(Msg::Path("/tmp/x.conf".into()));
        assert_eq!(
            state.update(Msg::Import),
            Some(Request::Import(PathBuf::from("/tmp/x.conf")))
        );
        // Busy until the application says it finished.
        assert_eq!(state.update(Msg::Import), None);
        state.finished("Imported.".into(), false);
        assert!(state.path.is_empty() && !state.busy);
        let _ = view(&state);
    }
}
