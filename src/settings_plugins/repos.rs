// SPDX-License-Identifier: GPL-3.0-or-later
//! The plugin repositories on the Plugins page: the plugins their lists offer (search, filter
//! by repository, Install / Update / Replace through the review) and the repositories
//! themselves (switch, remove, Fetch, the daily check, adding one after "Check" showed its key).
//!
//! Nothing here contacts a repository: "Fetch", "Check" and "Install" are requests the
//! application carries out (`plugin_app/repos.rs`).

use crate::present_view::{text, text_input};
use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};

use super::{
    action_button, danger_box, key_text, msg, powerful_pill, AvailableRow, Msg, RepoRow, State,
};
use crate::focus::{self, Spec};
use crate::fonts;
use crate::i18n::{count_text, fill, tr};
use crate::overlay;
use crate::plugin::repo::{self, Offer, RepoOrigin, RepoState, RepoUrl};
use crate::policy::{self, Locked};
use crate::settings_pages::{
    choice_pick, error_hint, locked_switch, muted, policy_hint, section, setting, switch_with,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind, PillKind};

/// The ids of the fields (keyboard focus).
pub const REPO_NAME_FIELD: &str = "plugins-repo-name";
pub const REPO_URL_FIELD: &str = "plugins-repo-url";
pub const REPO_KEY_FIELD: &str = "plugins-repo-key";
pub const SEARCH_FIELD: &str = "plugins-search";
/// At most this many plugins of the lists are shown at once.
pub const SHOWN_MAX: usize = 200;

/// The form "Add repository".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddForm {
    pub name: String,
    pub url: String,
    /// The key line the owner published (optional: "Check" shows the repository's key).
    pub key: String,
    /// Why "Check" did nothing.
    pub error: Option<String>,
    /// The address "Check" was pressed for (the probe in the snapshot belongs to it).
    pub checked: Option<String>,
}

impl AddForm {
    /// What "Check" sends: the address (normalised) and the key typed, if any; or why not.
    pub fn check(&self) -> Result<(String, Option<String>), String> {
        let name = self.name.trim();
        if !name.is_empty() && !repo::one_line(name, repo::MAX_REPO_NAME) {
            return Err(fill(
                tr("A name is one line of at most {max} characters."),
                &[("max", &repo::MAX_REPO_NAME.to_string())],
            ));
        }
        let url = RepoUrl::parse(self.url.trim()).map_err(|error| error.message())?;
        let key = match self.key.trim() {
            "" => None,
            key if repo::key_ok(key) => Some(key.to_owned()),
            _ => {
                return Err(
                    tr("This is not a key line of minisign.pub (it starts with RW).").to_owned(),
                )
            }
        };
        Ok((url.as_str().to_owned(), key))
    }
}

/// Whether "Install", "Update" or "Replace" is offered: a plugin installed from another source
/// may be replaced by the same or a newer version of the list.
pub(super) fn installable(offer: &Offer, elsewhere: bool) -> bool {
    match offer {
        Offer::Install | Offer::Update { .. } | Offer::Replace { .. } => true,
        Offer::Installed => elsewhere,
        Offer::Older { .. } | Offer::NeedsPatina(_) | Offer::NeedsNewer => false,
    }
}

/// The plugins of the list that fit the search text and the repository filter, in list order.
pub(super) fn matching(state: &State) -> Vec<&AvailableRow> {
    let needle = state.search.trim().to_lowercase();
    state
        .data
        .plugins
        .iter()
        .filter(|row| state.repo_filter.as_ref().is_none_or(|id| row.repo == *id))
        .filter(|row| {
            needle.is_empty()
                || [
                    row.title.as_str(),
                    row.entry.name.as_str(),
                    row.description.as_str(),
                    row.entry.author.as_str(),
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&needle))
        })
        .collect()
}

/// The section "Available plugins": search, repository filter and one row per plugin.
pub(super) fn available_section(state: &State) -> Option<Element<'_, Message>> {
    if policy::current().locked(Locked::Repos) {
        return None;
    }
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if state.data.plugins.is_empty() {
        rows.push(muted(
            tr("Press Fetch to load the plugin lists.").to_owned(),
        ));
        return Some(section(Some(tr("Available plugins")), rows));
    }
    let search = text_input(tr("Search plugins"), &state.search)
        .id(SEARCH_FIELD)
        .on_input(|typed| msg(Msg::Search(typed)))
        .size(dim::font_ui())
        .padding([dim::scaled(8.0), dim::space_l()])
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button_large()));
    let search = focus::control(
        search,
        Spec::text(SEARCH_FIELD.into()),
        dim::radius_button_large(),
    );
    // The repositories that have a list, for the filter.
    let mut listed: Vec<(&str, &str)> = Vec::new();
    for row in &state.data.plugins {
        if !listed.iter().any(|(id, _)| *id == row.repo) {
            listed.push((&row.repo, &row.repo_name));
        }
    }
    let mut options = vec![(0usize, tr("All repositories").to_owned())];
    options.extend(
        listed
            .iter()
            .enumerate()
            .map(|(index, (_, name))| (index + 1, (*name).to_owned())),
    );
    let selected = state
        .repo_filter
        .as_ref()
        .and_then(|id| listed.iter().position(|(listed, _)| listed == id))
        .map_or(0, |index| index + 1);
    let ids: Vec<String> = listed.iter().map(|(id, _)| (*id).to_owned()).collect();
    let filter = choice_pick(
        options,
        selected,
        move |index| {
            msg(Msg::RepoFilter(
                index.checked_sub(1).and_then(|at| ids.get(at).cloned()),
            ))
        },
        200.0,
    );
    rows.push(
        row![search, filter]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
    );
    let matching = matching(state);
    if matching.is_empty() {
        rows.push(muted(tr("No plugin fits the search.").to_owned()));
    }
    for plugin in matching.iter().take(SHOWN_MAX) {
        rows.push(available_row(state, plugin));
    }
    if matching.len() > SHOWN_MAX {
        rows.push(muted(fill(
            tr("{count} more – refine the search."),
            &[("count", &(matching.len() - SHOWN_MAX).to_string())],
        )));
    }
    if let Some(error) = &state.data.repo_error {
        rows.push(error_hint(error.clone()));
    }
    Some(section(
        Some(tr("Available plugins")),
        vec![column(rows).spacing(dim::space_m()).into()],
    ))
}

/// One plugin of a list: title, version, author and repository, description, rights, and what
/// can be done with it.
fn available_row<'a>(state: &'a State, plugin: &'a AvailableRow) -> Element<'a, Message> {
    let entry = &plugin.entry;
    let head = row![
        text(plugin.title.clone())
            .size(dim::font_ui())
            .font(fonts::UI_SEMIBOLD),
        text(entry.version.clone())
            .size(dim::font_caption())
            .color(crate::theme::tokens().text_weak),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let mut texts: Vec<Element<'a, Message>> = vec![
        head.into(),
        muted(fill(
            tr("{author} · {repository}"),
            &[("author", &entry.author), ("repository", &plugin.repo_name)],
        )),
        text(plugin.description.clone())
            .size(dim::font_small())
            .into(),
    ];
    let mut pills: Vec<Element<'a, Message>> = entry
        .rights
        .iter()
        .map(|right| overlay::pill(right.short_label(), PillKind::Neutral))
        .collect();
    if entry.powerful() {
        pills.push(powerful_pill());
    }
    if !pills.is_empty() {
        texts.push(row(pills).spacing(dim::space_s()).wrap().into());
    }
    let install = |label: &str, kind: ButtonKind| {
        action_button(
            label,
            (!state.data.inspecting).then(|| Msg::InstallFromRepo {
                repo: plugin.repo.clone(),
                name: entry.name.clone(),
            }),
            kind,
        )
    };
    let control: Element<'a, Message> = if !plugin.allowed {
        overlay::pill(tr("Not allowed by the system policy"), PillKind::Live)
    } else {
        match (&plugin.offer, plugin.elsewhere) {
            (Offer::NeedsPatina(version), _) => overlay::pill(
                &fill(tr("Needs Patina {version}"), &[("version", version)]),
                PillKind::Neutral,
            ),
            (Offer::NeedsNewer, _) => overlay::pill(tr("Needs a newer Patina"), PillKind::Neutral),
            (Offer::Older { .. }, _) => {
                overlay::pill(tr("Older than installed"), PillKind::Neutral)
            }
            (Offer::Installed, false) => overlay::pill(tr("Installed"), PillKind::Verdigris),
            (Offer::Install, _) => install(tr("Install"), ButtonKind::Primary),
            (Offer::Update { .. }, false) => install(tr("Update"), ButtonKind::Primary),
            (Offer::Update { .. } | Offer::Replace { .. } | Offer::Installed, _) => {
                install(tr("Replace"), ButtonKind::Secondary)
            }
        }
    };
    overlay::inset(
        row![
            container(column(texts).spacing(dim::space_xxs())).width(Length::Fill),
            control
        ]
        .spacing(dim::space_l())
        .align_y(Alignment::Center),
    )
    .padding([dim::scaled(10.0), dim::space_l()])
    .width(Length::Fill)
    .into()
}

/// "2026-01-31 12:00 UTC".
fn utc_minutes(at: u64) -> String {
    let (y, mo, d, h, mi, _) = crate::clock::civil(at);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02} UTC")
}

/// Where a repository stands, in a few words.
fn state_text(state: &RepoState) -> String {
    match state {
        RepoState::NotFetched => tr("Not fetched yet").to_owned(),
        RepoState::Fetched { at, plugins, .. } => fill(
            &count_text(
                *plugins,
                "Fetched {time}, 1 plugin",
                "Fetched {time}, {count} plugins",
            ),
            &[("time", &utc_minutes(*at))],
        ),
        // The danger box below the row says why.
        RepoState::Failed(error) if error.blocks() => tr("Blocked, see below").to_owned(),
        RepoState::Failed(error) => error.message(),
        RepoState::Blocked(reason) => reason.clone(),
    }
}

/// The section "Repositories": one row per repository, Fetch, the daily check, and the form to
/// add one.
pub(super) fn repos_section(state: &State) -> Element<'_, Message> {
    let policy = policy::current();
    let mut rows: Vec<Element<'_, Message>> = Vec::new();
    if policy.locked(Locked::Repos) {
        rows.push(muted(
            tr("The system policy does not allow plugin repositories.").to_owned(),
        ));
        return section(Some(tr("Repositories")), rows);
    }
    if state.data.repos.is_empty() {
        rows.push(muted(tr("No repositories.").to_owned()));
    }
    for repo in &state.data.repos {
        rows.push(repo_row(state, repo));
    }
    rows.extend(super::trust::keys_rows(state));
    let any_enabled = state
        .data
        .repos
        .iter()
        .any(|repo| repo.enabled && !matches!(repo.state, RepoState::Blocked(_)));
    let fetch = if state.data.fetching {
        action_button(tr("Fetching…"), None, ButtonKind::Primary)
    } else {
        action_button(
            tr("Fetch"),
            any_enabled.then_some(Msg::Fetch),
            ButtonKind::Primary,
        )
    };
    rows.push(
        row![
            muted(tr("Patina contacts repositories only when you press Fetch.").to_owned()),
            space::horizontal(),
            fetch
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    );
    rows.push(setting(
        tr("Check for plugin updates once a day").to_owned(),
        Some(tr("Only the lists are fetched; nothing is installed without you.").to_owned()),
        switch_with(state.data.check_daily, |on| msg(Msg::CheckDaily(on))),
    ));
    if policy.locked(Locked::UserRepos) {
        rows.push(setting(
            tr("Add repository…").to_owned(),
            Some(policy_hint()),
            locked_switch(false),
        ));
    } else if let Some(form) = &state.add {
        rows.push(add_form(state, form));
    } else {
        rows.push(
            row![
                space::horizontal(),
                action_button(
                    tr("Add repository…"),
                    Some(Msg::AddOpen),
                    ButtonKind::Secondary
                )
            ]
            .into(),
        );
    }
    if state.add.is_none() {
        if let (Some(error), true) = (&state.data.repo_error, state.data.plugins.is_empty()) {
            rows.push(error_hint(error.clone()));
        }
    }
    section(
        Some(tr("Repositories")),
        vec![column(rows).spacing(dim::space_m()).into()],
    )
}

/// One repository: name and pill, address, key and state, its switch and "Remove".
fn repo_row<'a>(state: &'a State, repo: &'a RepoRow) -> Element<'a, Message> {
    let mut name = row![text(repo.name.clone()).size(dim::font_ui())]
        .spacing(dim::space_m())
        .align_y(Alignment::Center);
    match repo.origin {
        RepoOrigin::Official => {
            name = name.push(overlay::pill(tr("Official"), PillKind::Verdigris))
        }
        RepoOrigin::Policy => {
            name = name.push(overlay::pill(
                tr("Set by the system policy"),
                PillKind::Neutral,
            ));
        }
        RepoOrigin::User => {}
    }
    let blocked = matches!(repo.state, RepoState::Blocked(_));
    if blocked {
        name = name.push(overlay::pill(
            tr("Not allowed by the system policy"),
            PillKind::Live,
        ));
    }
    let (trusted, trust_button) = super::trust::repo_controls(state, repo);
    if let Some(pill) = trusted {
        name = name.push(pill);
    }
    let details = format!(
        "{} · {} · {}",
        repo.url,
        repo::short_key(&repo.key),
        state_text(&repo.state)
    );
    let id = repo.id.clone();
    let official_locked =
        repo.origin == RepoOrigin::Official && policy::current().locked(Locked::OfficialRepo);
    let switch = if blocked || official_locked || repo.origin == RepoOrigin::Policy {
        locked_switch(repo.enabled && !blocked && !official_locked)
    } else {
        switch_with(repo.enabled, move |on| {
            msg(Msg::RepoEnabled(id.clone(), on))
        })
    };
    let mut controls = row![].spacing(dim::space_m()).align_y(Alignment::Center);
    let asks = state.confirm_repo_remove.as_deref() == Some(repo.id.as_str());
    // Not while a fetch runs (it would write the removed repository's list back).
    if repo.origin == RepoOrigin::User && !asks && !state.data.fetching {
        controls = controls.push(action_button(
            tr("Remove"),
            Some(Msg::RepoRemove(repo.id.clone())),
            ButtonKind::Secondary,
        ));
    }
    if let Some(button) = trust_button {
        controls = controls.push(button);
    }
    controls = controls.push(switch);
    let mut parts: Vec<Element<'a, Message>> =
        vec![crate::settings_pages::card_row(name, details, controls)];
    if let RepoState::Failed(error) = &repo.state {
        if error.blocks() {
            parts.push(danger_box(vec![
                text(fill(
                    tr("Repository “{name}” is blocked."),
                    &[("name", &repo.name)],
                ))
                .size(dim::font_ui())
                .font(fonts::UI_SEMIBOLD)
                .into(),
                text(error.message()).size(dim::font_small()).into(),
            ]));
        }
    }
    parts.extend(super::trust::repo_question(state, repo));
    if asks {
        parts.push(
            row![
                space::horizontal(),
                crate::settings_pages::confirm_row(
                    tr("Remove this repository? Its plugins stay installed."),
                    msg(Msg::RepoRemoveCancel),
                    tr("Remove"),
                    msg(Msg::RepoRemoveConfirm),
                )
            ]
            .into(),
        );
    }
    column(parts).spacing(dim::space_s()).into()
}

/// A field of the form "Add repository"; Enter presses "Check".
fn add_field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    let input = text_input(placeholder, value)
        .id(id)
        .on_input(on_input)
        .on_submit(msg(Msg::AddCheck))
        .size(dim::font_ui())
        .padding([dim::scaled(10.0), dim::space_l()])
        .width(Length::Fill)
        .style(overlay::input_style(dim::radius_button_large()));
    focus::control(input, Spec::text(id.into()), dim::radius_button_large())
}

/// The form "Add repository": name, address, key; "Check" shows the repository's key and list,
/// "Add" pins that key.
fn add_form<'a>(state: &'a State, form: &'a AddForm) -> Element<'a, Message> {
    let label = |label: &str| -> Element<'a, Message> {
        container(text(label.to_owned()).size(dim::font_ui()))
            .width(Length::Fixed(dim::scaled(90.0)))
            .into()
    };
    let line = |name: &str, field: Element<'a, Message>| -> Element<'a, Message> {
        row![label(name), field]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into()
    };
    let mut rows: Vec<Element<'a, Message>> = vec![
        overlay::section_label(tr("Add repository")),
        line(
            tr("Name"),
            add_field(
                REPO_NAME_FIELD,
                tr("Optional: the list's name"),
                &form.name,
                |text| msg(Msg::AddName(text)),
            ),
        ),
        line(
            tr("Address"),
            add_field(REPO_URL_FIELD, "https://…/", &form.url, |text| {
                msg(Msg::AddUrl(text))
            }),
        ),
        line(
            tr("Key"),
            add_field(
                REPO_KEY_FIELD,
                tr("Optional: from the repository's owner"),
                &form.key,
                |text| msg(Msg::AddKey(text)),
            ),
        ),
    ];
    if let Some(error) = &form.error {
        rows.push(error_hint(error.clone()));
    }
    let found = match (&form.checked, &state.data.probe) {
        (Some(_), Some(Ok(probe))) => Some(probe),
        _ => None,
    };
    if let (Some(_), Some(Err(error))) = (&form.checked, &state.data.probe) {
        rows.push(error_hint(error.clone()));
    }
    if let Some(error) = &state.data.repo_error {
        rows.push(error_hint(error.clone()));
    }
    if let Some(probe) = found {
        rows.push(muted(tr("Key:").to_owned()));
        rows.push(key_text(&probe.key));
        rows.push(muted(fill(
            &count_text(
                probe.plugins,
                "List: {name}, 1 plugin",
                "List: {name}, {count} plugins",
            ),
            &[("name", &probe.name)],
        )));
        rows.push(
            text(tr("Compare this key with the one the owner publishes.").to_owned())
                .size(dim::font_small())
                .font(fonts::UI_SEMIBOLD)
                .into(),
        );
    }
    let check = if state.data.probing {
        action_button(tr("Checking…"), None, ButtonKind::Secondary)
    } else {
        action_button(tr("Check"), Some(Msg::AddCheck), ButtonKind::Secondary)
    };
    let mut buttons = row![
        space::horizontal(),
        action_button(tr("Cancel"), Some(Msg::AddCancel), ButtonKind::Secondary),
        check
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    if found.is_some() {
        buttons = buttons.push(action_button(
            tr("Add"),
            Some(Msg::AddConfirm),
            ButtonKind::Primary,
        ));
    }
    rows.push(buttons.into());
    overlay::inset(column(rows).spacing(dim::space_m()))
        .padding(dim::space_l())
        .width(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_plugin_is_counted_in_the_singular() {
        let fetched = |plugins: usize| RepoState::Fetched {
            at: 0,
            plugins,
            skipped: 0,
        };
        assert_eq!(
            state_text(&fetched(1)),
            "Fetched 1970-01-01 00:00 UTC, 1 plugin"
        );
        assert_eq!(
            state_text(&fetched(3)),
            "Fetched 1970-01-01 00:00 UTC, 3 plugins"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let german = state_text(&fetched(1));
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(german, "Abgerufen 1970-01-01 00:00 UTC, 1 Plugin");
    }

    #[test]
    fn the_form_checks_address_name_and_key_before_it_asks() {
        let key = crate::plugin::test_sign::TestKey::new(7).key_line();
        let form = |name: &str, url: &str, key: &str| AddForm {
            name: name.into(),
            url: url.into(),
            key: key.into(),
            ..AddForm::default()
        };
        assert_eq!(
            form("", " https://plugins.example.com/p ", "").check(),
            Ok(("https://plugins.example.com/p/".into(), None))
        );
        assert_eq!(
            form(
                "Team",
                "https://plugins.example.com/p/",
                &format!(" {key} ")
            )
            .check(),
            Ok(("https://plugins.example.com/p/".into(), Some(key.clone())))
        );
        assert!(form("", "http://plugins.example.com/", "").check().is_err());
        assert!(form("", "plugins", "").check().is_err());
        assert!(form("", "https://plugins.example.com/", "RWQ")
            .check()
            .is_err());
        assert!(form("a\u{202E}b", "https://plugins.example.com/", "")
            .check()
            .is_err());
        assert!(form(&"n".repeat(61), "https://plugins.example.com/", "")
            .check()
            .is_err());
    }

    #[test]
    fn what_can_be_installed_from_a_list() {
        let from = || "1.0.0".to_owned();
        assert!(installable(&Offer::Install, false));
        assert!(installable(&Offer::Update { from: from() }, false));
        assert!(installable(&Offer::Replace { from: from() }, false));
        assert!(!installable(&Offer::Installed, false));
        assert!(installable(&Offer::Installed, true), "from another source");
        assert!(!installable(&Offer::Older { installed: from() }, true));
        assert!(!installable(&Offer::NeedsPatina("9.0.0".into()), false));
        assert!(!installable(&Offer::NeedsNewer, true));
    }
}
