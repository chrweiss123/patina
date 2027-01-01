// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Team library" page of the settings dialog: set up libraries (git URL and branch),
//! fetch and publish on click, the list of what a fetch brings with a choice for each
//! conflict, the list of what a publish sends, the items of a library with "Make a local
//! copy", and "Add to library" for own items. The libraries and every git job are the
//! application's (`library_app.rs`): the page shows what it is given and hands every action
//! over ([`Request`]).

use crate::present_view::text;
use iced::widget::{column, row, space};
use iced::{Alignment, Element, Length};

use crate::i18n::{count_text, fill, tr};
use crate::library::layout::Kind;
use crate::library::merge::{Change, Choice};
use crate::settings_pages::{
    button_of, choice_pick, confirm_row, error_hint, field, field_button, muted, note_hint, page,
    row_label, section, tick,
};
use crate::settings_ui::Message;
use crate::theme::{dim, ButtonKind};

/// The ids of the fields (keyboard focus).
pub const NAME_FIELD: &str = "library-name";
pub const URL_FIELD: &str = "library-url";
pub const BRANCH_FIELD: &str = "library-branch";
/// The branch when the field is left empty.
pub const DEFAULT_BRANCH: &str = "main";
/// The most items of a library listed on the page.
const MAX_LISTED: usize = 200;

/// What the application has to do for the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Add {
        name: String,
        url: String,
        branch: String,
    },
    /// Remove the library (its clone and state; the items stay as the user's own).
    Remove(String),
    Fetch(String),
    /// Fetch, then show what a publish would send.
    Publish(String),
    FetchAtStart(String, bool),
    /// The choice for the conflict at this path.
    Choose(String, Choice),
    Apply,
    Discard,
    /// Send the change at this index of the publish list, or not.
    Include(usize, bool),
    ConfirmPublish,
    CancelPublish,
    /// Add the own item (kind, name, plugin) to the library.
    Share(String, Kind, String, Option<String>),
    /// Make a local copy of the item at this path.
    Copy(String, String),
    /// The items of a library are shown: the own items for "Add to library" are needed.
    Expanded,
    /// Something for the "Relay library" sections (`modules/relay/team/share_app.rs`).
    Relay(crate::remote::team::share_page::Request),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Msg {
    Name(String),
    Url(String),
    Branch(String),
    Add,
    /// Fill in a URL the system policy offers.
    Preset(String),
    /// Show (or hide) the items of this library.
    Expand(String),
    AskRemove(String),
    Cancel,
    Confirmed,
    /// The own item chosen for "Add to library".
    Pick(usize),
    Do(Request),
    /// A message of the "Relay library" sections.
    Relay(crate::remote::team::share_page::Msg),
}

/// An item of a library as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub kind: Kind,
    pub name: String,
    /// Added here, not yet published.
    pub unpublished: bool,
}

/// A library as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub url: String,
    pub branch: String,
    pub fetch_at_start: bool,
    pub status: Option<(String, bool)>,
    /// Why the system policy refuses it.
    pub refused: Option<String>,
    pub items: Vec<Item>,
}

/// A conflict as the page lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictView {
    pub path: String,
    pub kind: Kind,
    pub name: String,
    /// Whether my side still has the item (else I removed it).
    pub mine: bool,
    /// Whether the library still has it.
    pub theirs: bool,
    pub choice: Option<Choice>,
}

/// What a fetch brings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReviewView {
    pub library: String,
    pub incoming: Vec<(Kind, String, Change)>,
    pub conflicts: Vec<ConflictView>,
}

/// What a publish would send: kind, name, change, sent or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutgoingView {
    pub library: String,
    pub changes: Vec<(Kind, String, Change, bool)>,
}

/// An own item that can be added to a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub kind: Kind,
    pub name: String,
    pub plugin: Option<String>,
}

impl Candidate {
    fn label(&self) -> String {
        match &self.plugin {
            Some(plugin) => format!("{} · {plugin} · {}", self.kind.label(), self.name),
            None => format!("{} · {}", self.kind.label(), self.name),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub name: String,
    pub url: String,
    pub branch: String,
    /// Why the last "Add" did not work.
    pub error: Option<String>,
    pub confirm: Option<String>,
    pub expanded: Option<String>,
    pub pick: usize,
    pub rows: Vec<Row>,
    pub review: Option<ReviewView>,
    pub outgoing: Option<OutgoingView>,
    pub candidates: Vec<Candidate>,
    /// The library a git job runs for.
    pub busy: Option<String>,
    /// Why no library can be used (policy, no git).
    pub blocked: Option<String>,
    /// The URLs the system policy allows (offered with one click).
    pub presets: Vec<String>,
    /// Library folders whose state could not be read (left alone).
    pub unreadable: usize,
    /// The "Relay library" sections (shared folders over a relay).
    pub relay: crate::remote::team::share_page::State,
}

/// "Added", "Changed", "Removed".
fn change_label(change: Change) -> &'static str {
    match change {
        Change::Added => tr("Added"),
        Change::Changed => tr("Changed"),
        Change::Removed => tr("Removed"),
    }
}

impl State {
    /// A library was added: the form is emptied.
    pub fn added(&mut self) {
        self.name.clear();
        self.url.clear();
        self.branch.clear();
        self.error = None;
    }

    /// Keeps the page's own choices in range after the application's data changed.
    pub fn trim(&mut self) {
        self.pick = self.pick.min(self.candidates.len().saturating_sub(1));
        let known = |id: &Option<String>| {
            id.as_ref()
                .is_none_or(|id| self.rows.iter().any(|row| row.id == *id))
        };
        if !known(&self.expanded) {
            self.expanded = None;
        }
        if !known(&self.confirm) {
            self.confirm = None;
        }
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Name(name) => self.name = name,
            Msg::Url(url) => self.url = url,
            Msg::Branch(branch) => self.branch = branch,
            Msg::Preset(url) => self.url = url,
            Msg::Add => {
                self.error = None;
                let branch = match self.branch.trim() {
                    "" => DEFAULT_BRANCH.to_owned(),
                    branch => branch.to_owned(),
                };
                return Some(Request::Add {
                    name: self.name.trim().to_owned(),
                    url: self.url.trim().to_owned(),
                    branch,
                });
            }
            Msg::Expand(id) => {
                self.expanded = (self.expanded.as_ref() != Some(&id)).then_some(id);
                self.pick = 0;
                if self.expanded.is_some() {
                    return Some(Request::Expanded);
                }
            }
            Msg::AskRemove(id) => self.confirm = Some(id),
            Msg::Cancel => self.confirm = None,
            Msg::Confirmed => return self.confirm.take().map(Request::Remove),
            Msg::Pick(index) => self.pick = index,
            Msg::Do(request) => return Some(request),
            Msg::Relay(msg) => return self.relay.update(msg).map(Request::Relay),
        }
        None
    }
}

fn msg(msg: Msg) -> Message {
    Message::Library(msg)
}

fn act(request: Request) -> Message {
    msg(Msg::Do(request))
}

pub fn view(state: &State) -> Element<'_, Message> {
    let mut intro = vec![muted(
        tr("A team library is a git repository with shared snippets, runbooks, host lists, rules and plugin data. Patina uses your git with your own credentials and stores no password. Nothing is fetched or published without a click.")
            .to_owned(),
    )];
    if let Some(why) = &state.blocked {
        intro.push(error_hint(why.clone()));
    }
    if state.unreadable > 0 {
        intro.push(note_hint(count_text(
            state.unreadable,
            "1 library folder could not be read; Patina leaves it alone.",
            "{count} library folders could not be read; Patina leaves them alone.",
        )));
    }
    let usable = state.blocked.is_none();
    let mut sections = vec![section(Some(tr("How it works")), intro)];
    if let Some(review) = &state.review {
        sections.push(section(
            Some(tr("Changes from the library")),
            review_rows(review, state.busy.is_none()),
        ));
    }
    if let Some(outgoing) = &state.outgoing {
        sections.push(section(Some(tr("Publish")), outgoing_rows(state, outgoing)));
    }
    let mut list: Vec<Element<'_, Message>> = Vec::new();
    if state.rows.is_empty() {
        list.push(muted(tr("No team library yet.").to_owned()));
    }
    for library in &state.rows {
        list.push(library_row(state, library, usable));
    }
    sections.push(section(Some(tr("Libraries")), list));
    sections.push(section(Some(tr("Add a library")), add_rows(state, usable)));
    sections.extend(crate::remote::team::share_page::sections(&state.relay));
    sections.push(section(
        Some(tr("Notes")),
        vec![note_hint(
            tr("Rules from a library always arrive switched off and never run without asking until you switch them on here.")
                .to_owned(),
        )],
    ));
    page(sections)
}

fn library_row<'a>(state: &'a State, library: &'a Row, usable: bool) -> Element<'a, Message> {
    if state.confirm.as_deref() == Some(library.id.as_str()) {
        return confirm_row(
            &fill(
                tr("Remove the library “{name}”? Its items stay here as your own."),
                &[("name", &library.name)],
            ),
            msg(Msg::Cancel),
            tr("Remove"),
            msg(Msg::Confirmed),
        );
    }
    let busy = state.busy.is_some();
    let can_sync = usable && !busy && library.refused.is_none();
    let this_busy = state.busy.as_deref() == Some(library.id.as_str());
    let mut detail = format!("{} · {}", library.url, library.branch);
    detail += " · ";
    detail += &count_text(library.items.len(), "1 item", "{count} items");
    let mut texts = column![
        text(library.name.clone()).size(dim::font_ui()),
        crate::overlay::hint(detail)
    ]
    .spacing(dim::space_xxs())
    .width(Length::Fill);
    if let Some(why) = &library.refused {
        texts = texts.push(error_hint(why.clone()));
    }
    match &library.status {
        Some((status, true)) => texts = texts.push(error_hint(status.clone())),
        Some((status, false)) => texts = texts.push(muted(status.clone())),
        None => {}
    }
    let expanded = state.expanded.as_deref() == Some(library.id.as_str());
    let head = row![
        texts,
        button_of(
            if this_busy {
                tr("Working…")
            } else {
                tr("Fetch")
            },
            ButtonKind::Secondary,
            can_sync.then(|| act(Request::Fetch(library.id.clone()))),
        ),
        button_of(
            tr("Publish"),
            ButtonKind::Primary,
            can_sync.then(|| act(Request::Publish(library.id.clone()))),
        ),
        button_of(
            if expanded {
                tr("Hide items")
            } else {
                tr("Items")
            },
            ButtonKind::Secondary,
            Some(msg(Msg::Expand(library.id.clone()))),
        ),
        button_of(
            tr("Remove"),
            ButtonKind::Danger,
            (!this_busy).then(|| msg(Msg::AskRemove(library.id.clone()))),
        ),
    ]
    .spacing(dim::space_m())
    .align_y(Alignment::Center);
    let id = library.id.clone();
    let mut body = column![
        head,
        tick(
            tr("Fetch when Patina starts"),
            library.fetch_at_start,
            move |on| act(Request::FetchAtStart(id.clone(), on)),
        )
    ]
    .spacing(dim::space_s())
    .padding([dim::space_m(), 0.0]);
    if expanded {
        body = body.push(items_rows(state, library));
    }
    body.into()
}

fn items_rows<'a>(state: &'a State, library: &'a Row) -> Element<'a, Message> {
    // A job may change the library's items: nothing is added or copied meanwhile.
    let idle = state.busy.is_none();
    let mut rows = column![].spacing(dim::space_xs());
    if library.items.is_empty() {
        rows = rows.push(muted(tr("No items from this library here yet.").to_owned()));
    }
    for item in library.items.iter().take(MAX_LISTED) {
        let mut label = format!("{} · {}", item.kind.label(), item.name);
        if item.unpublished {
            label = format!("{label} · {}", tr("not yet published"));
        }
        rows = rows.push(
            row![
                text(label).size(dim::font_ui()).width(Length::Fill),
                button_of(
                    tr("Make a local copy"),
                    ButtonKind::Secondary,
                    idle.then(|| act(Request::Copy(library.id.clone(), item.path.clone()))),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center),
        );
    }
    if library.items.len() > MAX_LISTED {
        rows = rows.push(muted(count_text(
            library.items.len() - MAX_LISTED,
            "… and 1 more",
            "… and {count} more",
        )));
    }
    if !state.candidates.is_empty() {
        let options: Vec<(usize, String)> = state
            .candidates
            .iter()
            .enumerate()
            .map(|(index, candidate)| (index, candidate.label()))
            .collect();
        let chosen = state
            .candidates
            .get(state.pick)
            .filter(|_| idle)
            .map(|candidate| {
                act(Request::Share(
                    library.id.clone(),
                    candidate.kind,
                    candidate.name.clone(),
                    candidate.plugin.clone(),
                ))
            });
        rows = rows.push(row_label(tr("Add to this library")));
        rows = rows.push(
            row![
                choice_pick(options, state.pick, |index| msg(Msg::Pick(index)), 360.0),
                button_of(tr("Add"), ButtonKind::Secondary, chosen),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center),
        );
    }
    rows.into()
}

/// `idle`: no job runs (while one does, the review cannot be changed).
fn review_rows(review: &ReviewView, idle: bool) -> Vec<Element<'_, Message>> {
    let mut rows: Vec<Element<'_, Message>> = vec![muted(fill(
        tr("From “{name}”. Nothing changes here until you apply it."),
        &[("name", &review.library)],
    ))];
    for (kind, name, change) in &review.incoming {
        rows.push(
            text(format!(
                "{} · {} · {name}",
                change_label(*change),
                kind.label()
            ))
            .size(dim::font_ui())
            .into(),
        );
    }
    for conflict in &review.conflicts {
        let what = match (conflict.mine, conflict.theirs) {
            (true, true) => tr("changed here and in the library"),
            (false, _) => tr("removed here, changed in the library"),
            (_, false) => tr("changed here, removed in the library"),
        };
        let chosen = |choice: Choice| {
            if conflict.choice == Some(choice) {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            }
        };
        let choose =
            |choice: Choice| idle.then(|| act(Request::Choose(conflict.path.clone(), choice)));
        rows.push(
            column![
                text(format!(
                    "{} · {} · {}",
                    tr("Conflict"),
                    conflict.kind.label(),
                    conflict.name
                ))
                .size(dim::font_ui()),
                crate::overlay::hint(what.to_owned()),
                row![
                    button_of(tr("Keep mine"), chosen(Choice::Mine), choose(Choice::Mine)),
                    button_of(
                        tr("Take theirs"),
                        chosen(Choice::Theirs),
                        choose(Choice::Theirs)
                    ),
                    button_of(tr("Keep both"), chosen(Choice::Both), choose(Choice::Both)),
                ]
                .spacing(dim::space_m()),
            ]
            .spacing(dim::space_xs())
            .into(),
        );
    }
    let ready = review
        .conflicts
        .iter()
        .all(|conflict| conflict.choice.is_some());
    if !ready {
        rows.push(note_hint(
            tr("Choose for every conflict what to keep: nothing is overwritten without your choice.")
                .to_owned(),
        ));
    }
    rows.push(
        row![
            space::horizontal(),
            button_of(
                tr("Discard"),
                ButtonKind::Secondary,
                idle.then(|| act(Request::Discard))
            ),
            button_of(
                tr("Apply"),
                ButtonKind::Primary,
                (ready && idle).then(|| act(Request::Apply))
            ),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    rows
}

fn outgoing_rows<'a>(state: &'a State, outgoing: &'a OutgoingView) -> Vec<Element<'a, Message>> {
    let mut rows: Vec<Element<'a, Message>> = vec![muted(fill(
        tr("To “{name}”: a commit with your git name, pushed without force."),
        &[("name", &outgoing.library)],
    ))];
    for (index, (kind, name, change, include)) in outgoing.changes.iter().enumerate() {
        let label = format!("{} · {} · {name}", change_label(*change), kind.label());
        rows.push(tick(&label, *include, move |on| {
            act(Request::Include(index, on))
        }));
    }
    let any = outgoing.changes.iter().any(|change| change.3);
    rows.push(
        row![
            space::horizontal(),
            button_of(
                tr("Cancel"),
                ButtonKind::Secondary,
                Some(act(Request::CancelPublish))
            ),
            button_of(
                tr("Publish"),
                ButtonKind::Primary,
                (any && state.busy.is_none()).then(|| act(Request::ConfirmPublish)),
            ),
        ]
        .spacing(dim::space_m())
        .into(),
    );
    rows
}

fn add_rows(state: &State, usable: bool) -> Vec<Element<'_, Message>> {
    let mut rows = vec![
        row_label(tr("Name")),
        field(
            NAME_FIELD,
            tr("Ops team"),
            &state.name,
            |v| msg(Msg::Name(v)),
            Length::Fill,
        ),
        row_label(tr("Git URL")),
        field(
            URL_FIELD,
            "git@git.example.com:team/library.git",
            &state.url,
            |v| msg(Msg::Url(v)),
            Length::Fill,
        ),
        row_label(tr("Branch")),
        row![
            field(
                BRANCH_FIELD,
                DEFAULT_BRANCH,
                &state.branch,
                |v| msg(Msg::Branch(v)),
                Length::Fill
            ),
            field_button(
                tr("Add library"),
                ButtonKind::Primary,
                (usable && !state.name.trim().is_empty() && !state.url.trim().is_empty())
                    .then(|| msg(Msg::Add)),
            ),
        ]
        .spacing(dim::space_m())
        .align_y(Alignment::Center)
        .into(),
    ];
    if let Some(error) = &state.error {
        rows.push(error_hint(error.clone()));
    }
    for url in &state.presets {
        rows.push(
            row![
                text(url.clone()).size(dim::font_ui()).width(Length::Fill),
                button_of(
                    tr("Use this URL"),
                    ButtonKind::Secondary,
                    Some(msg(Msg::Preset(url.clone()))),
                ),
            ]
            .spacing(dim::space_m())
            .align_y(Alignment::Center)
            .into(),
        );
    }
    rows.push(muted(
        tr("ssh needs your key in the ssh agent and a known host key; https uses your git credential helper.")
            .to_owned(),
    ));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_hands_every_action_over_and_asks_before_removing() {
        let mut state = State::default();
        let _ = view(&state);
        state.update(Msg::Name(" Ops ".into()));
        state.update(Msg::Url("/srv/git/ops.git".into()));
        assert_eq!(
            state.update(Msg::Add),
            Some(Request::Add {
                name: "Ops".into(),
                url: "/srv/git/ops.git".into(),
                branch: DEFAULT_BRANCH.into(),
            })
        );
        state.rows = vec![Row {
            id: "ops".into(),
            name: "Ops".into(),
            url: "/srv/git/ops.git".into(),
            branch: "main".into(),
            fetch_at_start: false,
            status: Some(("Fetched".into(), false)),
            refused: None,
            items: vec![Item {
                path: "snippets/disk.toml".into(),
                kind: Kind::Snippet,
                name: "Disk".into(),
                unpublished: false,
            }],
        }];
        state.candidates = vec![Candidate {
            kind: Kind::Rule,
            name: "Mine".into(),
            plugin: None,
        }];
        state.review = Some(ReviewView {
            library: "Ops".into(),
            incoming: vec![(Kind::Snippet, "Disk".into(), Change::Changed)],
            conflicts: vec![ConflictView {
                path: "rules/x.toml".into(),
                kind: Kind::Rule,
                name: "X".into(),
                mine: true,
                theirs: false,
                choice: None,
            }],
        });
        state.outgoing = Some(OutgoingView {
            library: "Ops".into(),
            changes: vec![(Kind::Snippet, "Disk".into(), Change::Changed, true)],
        });
        state.update(Msg::Expand("ops".into()));
        let _ = view(&state);
        assert_eq!(state.update(Msg::AskRemove("ops".into())), None);
        let _ = view(&state);
        assert_eq!(
            state.update(Msg::Confirmed),
            Some(Request::Remove("ops".into()))
        );
        state.rows.clear();
        state.trim();
        assert_eq!(state.expanded, None);
        assert_eq!(state.update(Msg::Do(Request::Apply)), Some(Request::Apply));
    }
}
