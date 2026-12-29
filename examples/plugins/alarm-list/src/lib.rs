// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-list": the open alarms of a monitoring server in a sidebar, with a
//! filter editor (plugin API 5). It is meant as a template for real plugins: copy the folder,
//! change [`SERVER`], the manifest and `alarms.rs`, and keep the rest.
//!
//! The flow:
//!
//! - `start` (once after loading), the timer `poll` and the palette command `refresh` fetch the
//!   list from the server: one HTTPS request that Patina makes (with the token from the keyring,
//!   gzip and the manifest's limits of 32 MiB and 90 seconds). The `fetched` call keeps the list
//!   in the store, sets the element in the header, shows a notice for new critical alarms,
//!   (re)starts the timer with the interval of the settings and asks Patina to read the sidebar
//!   again where it is open (`refresh_panel`): its `refresh` is answered with what changed.
//! - The sidebar `alarms` is a layout tree of API 5 (`sidebar.rs`): a header with the counts,
//!   tiles per severity, a search field, the filters as chips and a keyed list whose items
//!   unfold their fields and buttons (connect, insert host or message, copy all fields). After
//!   the first tree the answers carry only what changed (`update`): "refresh" fetches the list
//!   again and sends the new, changed and removed items; the search, the filter set, the
//!   grouping and a removed chip do the same.
//! - The sidebar `filters` is the filter editor (a form of API 4: an API 5 plugin may still
//!   answer with the element list). "Apply" keeps the filters in the store, shows the list and
//!   sets the header for the new filters. "Export…" and "Import…" save and open the filters as
//!   a JSON file through Patina's dialog.
//!
//! - API 4 adds to Patina's own interface: an entry in the header bar with the time of the last
//!   fetch (right `status.bar`), a card on host names in panes with the host's open alarms
//!   (right `hover.host`) and an entry in the context menu of host names (right `menu.host`);
//!   the header element has counters.
//!
//! What is kept in the store: the filters ([`FILTERS_KEY`]), the last list ([`CACHE`]), the
//! ids of the critical alarms already seen ([`SEEN`]), so a restart of Patina does not announce
//! them again, the choices in the sidebar ([`VIEW`]) and what the sidebar was sent last
//! ([`SENT`]).

mod alarms;
mod filters;
mod sidebar;
mod view;

use std::collections::BTreeSet;

use patina_plugin_sdk::display::{Level, Notice};
use patina_plugin_sdk::panel::PanelEvent;
use patina_plugin_sdk::{store, Action, Call, Fetch, FileResult, Request, Response};

use alarms::{Alarm, Cache};
use filters::FilterSet;
use sidebar::{Sent, ViewState};
use view::Context;

/// The monitoring server (also in the manifest's `[network]` and `[secret]`).
const SERVER: &str = "https://alarms.example.com";
/// The path of the list, unless the settings name another.
const PATH: &str = "/api/v2/alarms";
/// The id of the request (and of its response).
const REQUEST: &str = "alarms";
/// The timer that polls, and its interval unless the settings name another.
const TIMER: &str = "poll";
const INTERVAL: u32 = 60;
/// The manifest's `timer_min_interval`: a shorter interval would refuse the answer.
const MIN_INTERVAL: u32 = 15;
/// The palette command that fetches now.
const REFRESH: &str = "refresh";
/// The context menu entry of the manifest (on host names).
const HOST_MENU: &str = "host-alarms";
/// The sidebars of the manifest.
pub const LIST: &str = "alarms";
pub const FILTERS: &str = "filters";
/// The keys in the store.
pub const CACHE: &str = "cache";
pub const SEEN: &str = "seen";
pub const FILTERS_KEY: &str = "filters";
pub const VIEW: &str = "view";
pub const SENT: &str = "sent";
/// The suggested name of an export, and the largest file an import takes.
const EXPORT_NAME: &str = "alarm-filters.json";
const MAX_IMPORT: u64 = 1 << 20;

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Start | Call::Timer(TIMER) | Call::Command(REFRESH) => fetch(request),
        // The list fetched for the sidebar ("refresh"): what changed in the sidebar, nothing
        // else (a sidebar's answer carries only its tree and sidebar actions).
        Call::Fetched("panel") => {
            let cache = keep(request);
            sidebar_answer(&cache, &load_filters(), &load_view(), request, true)
        }
        Call::Fetched(_) => background(request),
        Call::Panel(LIST) => list_event(request),
        Call::Panel(FILTERS) => filters_event(request),
        Call::File(result) => file(request, result),
        Call::Menu(HOST_MENU) => host_menu(request),
        Call::Hover(host) => {
            let cx = context(request);
            let cache = load_cache();
            let alarms = view::of_host(&cache, &active_filters(), host, cx.now);
            // `{}`: no card for a host without alarms.
            view::card(&alarms, host, cx.german).map_or_else(Response::empty, Response::card)
        }
        // A timer of an older version, or a call of a newer Patina.
        _ => Response::empty(),
    }
}

patina_plugin_sdk::patina_plugin!(handle);

/// The request for the list.
fn fetch(request: &Request) -> Response {
    let path = request
        .setting_text("path")
        .filter(|path| path.starts_with('/'))
        .unwrap_or(PATH);
    Response::fetch(
        vec![Fetch::get(REQUEST, &format!("{SERVER}{path}"))
            .secret()
            .header("accept", "application/json")],
        None,
    )
}

/// The end of a fetch in the background (`start`, timer, command): keep the list, set the
/// header, tell about new critical alarms, keep the timer running.
fn background(request: &Request) -> Response {
    let cache = keep(request);
    let filters = load_view().filters(&load_filters());
    let cx = context(request);
    let mut actions = vec![Action::Header(Some(view::header(&cache, &filters, &cx)))];
    let fresh = fresh_critical(&cache, &filters, cx.now);
    if !fresh.is_empty() {
        actions.push(Action::Notice(view::notice(&fresh, cx.german)));
    }
    // An open sidebar shows the new list (Patina asks with `refresh` only where it is open).
    actions.push(Action::RefreshPanel {
        id: LIST.to_owned(),
    });
    // Every time: the same interval keeps the timer's schedule, a new one from the settings
    // takes effect at once.
    Response::actions(actions)
        .timer(TIMER, interval(request))
        .status_bar(vec![view::fetch_entry(&cache, &cx)])
}

/// "Alarms of this host" in the context menu of a host name: how many, and a button that opens
/// the list. A `menu` call makes no requests, so it answers from the store.
fn host_menu(request: &Request) -> Response {
    let cx = context(request);
    let host = request.host.as_deref().unwrap_or_default();
    let count = view::of_host(&load_cache(), &active_filters(), host, cx.now).len();
    let text = format!("{host}: {}", view::open_alarms(count, cx.german));
    Response::notice(Notice::new(&text, Level::Info).panel(t(cx.german, "Show", "Anzeigen"), LIST))
}

/// Reads the response into the cache and keeps it in the store. A failed fetch keeps the alarms
/// of the last one and notes why.
fn keep(request: &Request) -> Cache {
    let mut cache = load_cache();
    let result = match request.response(REQUEST) {
        Some(response) if response.ok() => alarms::parse(response.body.as_deref().unwrap_or("")),
        Some(response) => Err(match (&response.error, response.status) {
            (Some(error), _) => error.clone(),
            (None, Some(status)) => format!("HTTP {status}"),
            (None, None) => "no answer".to_owned(),
        }),
        None => Err("no answer".to_owned()),
    };
    match result {
        Ok(alarms) => {
            cache.alarms = alarms;
            cache.error = None;
            cache.fetched_ms = request.now_ms.unwrap_or_default();
        }
        Err(error) => cache.error = Some(error),
    }
    if let Err(error) = store::set_json(CACHE, &cache) {
        // The list still shows now; it is only not there for the next sidebar.
        cache.error = Some(format!("the list could not be kept: {error}"));
    }
    cache
}

/// The critical alarms (and emergencies) the filters let through that were not open at the
/// last fetch. Remembers the critical alarms that are open now (all of them: a filter changed later does not make old
/// alarms new).
fn fresh_critical<'a>(cache: &'a Cache, filters: &FilterSet, now: u64) -> Vec<&'a Alarm> {
    if cache.error.is_some() {
        return Vec::new();
    }
    let seen: BTreeSet<String> = store::get_json(SEEN).ok().flatten().unwrap_or_default();
    let critical: BTreeSet<&str> = cache
        .alarms
        .iter()
        .filter(|alarm| alarm.severity.urgent())
        .map(|alarm| alarm.id.as_str())
        .collect();
    let _ = store::set_json(SEEN, &critical);
    view::shown(&cache.alarms, filters, now)
        .into_iter()
        .filter(|alarm| alarm.severity.urgent() && !seen.contains(&alarm.id))
        .collect()
}

/// An event in the sidebar "alarms".
fn list_event(request: &Request) -> Response {
    let saved = load_filters();
    let mut view = load_view();
    match request.panel_event() {
        Some(PanelEvent::Click { id, .. }) if id == sidebar::REFRESH => fetch(request),
        Some(PanelEvent::Click { id, .. }) if id == sidebar::SETTINGS => {
            Response::empty().with_actions(vec![Action::OpenSettings {}])
        }
        Some(PanelEvent::Click { id, .. }) if id == sidebar::ADD_FILTER => Response::empty()
            .with_actions(vec![Action::OpenPanel {
                id: FILTERS.to_owned(),
            }]),
        Some(PanelEvent::Click {
            id,
            list: Some(_),
            key: Some(key),
        }) => item_click(request, &id, &key),
        Some(PanelEvent::Remove { id, .. }) => {
            let mut filters = saved.clone();
            if id == sidebar::CHIP_SEVERITY {
                filters.min_severity = alarms::Severity::Info;
            } else if id == sidebar::CHIP_AGE {
                filters.max_age_min = 0;
            } else if let Some(rule) = id
                .strip_prefix(sidebar::CHIP_RULE)
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| filters.rules.get_mut(index))
            {
                // Off, not gone: the editor still has it.
                rule.enabled = false;
            }
            if filters != saved {
                if let Err(error) = store::set_json(FILTERS_KEY, &filters) {
                    return Response::error(&error.to_string());
                }
            }
            sidebar_answer(&load_cache(), &filters, &view, request, true)
        }
        Some(PanelEvent::Change { id, value, .. }) => {
            let text = value.as_str().unwrap_or_default();
            match id.as_str() {
                sidebar::SEARCH => view.search = text.chars().take(200).collect(),
                sidebar::SET => view.all = text == "all",
                sidebar::GROUP => view.group = sidebar::Group::of(text).unwrap_or_default(),
                _ => return Response::empty(),
            }
            let _ = store::set_json(VIEW, &view);
            sidebar_answer(&load_cache(), &saved, &view, request, true)
        }
        // After a fetch in the background (`refresh_panel`): what changed since the last answer.
        Some(PanelEvent::Refresh) => sidebar_answer(&load_cache(), &saved, &view, request, true),
        // Opened, or "Read again" (F5): the whole tree.
        _ => sidebar_answer(&load_cache(), &saved, &view, request, false),
    }
}

/// The sidebar's answer: an update when `changes` and the store knows what was sent last, else
/// the whole tree. Keeps what it sends.
fn sidebar_answer(
    cache: &Cache,
    saved: &FilterSet,
    view: &ViewState,
    request: &Request,
    changes: bool,
) -> Response {
    let before: Option<Sent> = changes
        .then(|| store::get_json(SENT).ok().flatten())
        .flatten();
    let (answer, sent) = sidebar::answer(cache, saved, view, &context(request), before.as_ref());
    if store::set_json(SENT, &sent).is_err() {
        // Without the record the next answer can only be a whole tree.
        let _ = store::delete(SENT);
    }
    answer
}

/// A button of an open list item.
fn item_click(request: &Request, id: &str, key: &str) -> Response {
    let cache = load_cache();
    let cx = context(request);
    let Some(alarm) = cache.alarms.iter().find(|alarm| alarm.id == key) else {
        // Gone since the tree was drawn: show the list as it is now.
        return sidebar_answer(&cache, &load_filters(), &load_view(), request, true);
    };
    let action = match id {
        sidebar::CONNECT if view::host_ok(&alarm.host) => Action::OpenHost {
            name: alarm.host.clone(),
            user: view::user_ok(cx.user).then(|| cx.user.to_owned()),
            connect: None,
            target: None,
            live: false,
        },
        sidebar::INSERT_HOST => Action::Input {
            text: alarm.host.clone(),
        },
        sidebar::INSERT_MESSAGE => match patina_plugin_sdk::sendable(&alarm.text) {
            Some(text) => Action::Input {
                text: text.replace('\n', " "),
            },
            None => return Response::empty(),
        },
        sidebar::COMMAND => match view::input_line(cx.input, alarm) {
            Some(text) => Action::Input { text },
            None => return Response::empty(),
        },
        sidebar::COPY => Action::Copy {
            text: sidebar::all_fields(alarm, &cx),
        },
        _ => return Response::empty(),
    };
    Response::empty().with_actions(vec![action])
}

/// An event in the sidebar "filters".
fn filters_event(request: &Request) -> Response {
    let german = request.german();
    if let Some(event) = request.form_event() {
        if !event.submitted() {
            // Cancel: Patina puts the values back by itself.
            return Response::empty();
        }
        let filters = FilterSet::from_form(&event);
        if let Err(error) = store::set_json(FILTERS_KEY, &filters) {
            return Response::error(&error.to_string());
        }
        // Show the result; the header follows the filters at once.
        let header = view::header(
            &load_cache(),
            &load_view().filters(&filters),
            &context(request),
        );
        return Response::panel(view::filters(&filters, german)).with_actions(vec![
            Action::OpenPanel {
                id: LIST.to_owned(),
            },
            Action::Header(Some(header)),
        ]);
    }
    match request.panel_event() {
        // The user's click is the reason for the dialog; they confirm the file there.
        Some(PanelEvent::Click { id, .. }) if id == view::EXPORT => {
            Response::save_text(EXPORT_NAME, &load_filters().export(), None)
        }
        Some(PanelEvent::Click { id, .. }) if id == view::IMPORT => {
            Response::open_file(&["json"], Some(MAX_IMPORT), false, None)
        }
        _ => Response::panel(view::filters(&load_filters(), german)),
    }
}

/// The outcome of the file dialog.
fn file(request: &Request, result: &FileResult) -> Response {
    let german = request.german();
    let name = result.name.as_deref().unwrap_or_default();
    if result.cancelled() {
        return Response::empty();
    }
    if result.op == "save" {
        let text = format!(
            "{} {name}",
            t(german, "Filters exported to", "Filter exportiert nach")
        );
        return Response::notice(Notice::new(&text, Level::Info));
    }
    let imported = result
        .text
        .as_deref()
        .ok_or_else(|| "no text".to_owned())
        .and_then(FilterSet::import);
    let notice = match imported {
        Ok(filters) => match store::set_json(FILTERS_KEY, &filters) {
            Ok(()) => Notice::new(
                &format!(
                    "{} {name}",
                    t(german, "Filters imported from", "Filter importiert aus")
                ),
                Level::Info,
            )
            .panel(t(german, "Show", "Anzeigen"), FILTERS),
            Err(error) => Notice::new(&error.to_string(), Level::Error),
        },
        Err(error) => Notice::new(
            &format!(
                "{} {name}: {error}",
                t(german, "Not imported", "Nicht importiert")
            ),
            Level::Warning,
        ),
    };
    Response::notice(notice)
}

fn load_cache() -> Cache {
    store::get_json(CACHE).ok().flatten().unwrap_or_default()
}

fn load_view() -> ViewState {
    store::get_json(VIEW).ok().flatten().unwrap_or_default()
}

/// The filters in force: the saved ones, unless the sidebar shows all alarms.
fn active_filters() -> FilterSet {
    load_view().filters(&load_filters())
}

fn load_filters() -> FilterSet {
    store::get_json(FILTERS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// The poll interval of the settings, never below the manifest's `timer_min_interval`.
fn interval(request: &Request) -> u32 {
    request.setting_number("interval").map_or(INTERVAL, |secs| {
        secs.clamp(i64::from(MIN_INTERVAL), 86_400) as u32
    })
}

fn context(request: &Request) -> Context<'_> {
    Context {
        german: request.german(),
        now: request.now_ms.unwrap_or_default() / 1000,
        offset: request
            .tz
            .as_ref()
            .map_or(0, |tz| i64::from(tz.offset_secs)),
        user: request.setting_text("user").unwrap_or_default().trim(),
        input: request.setting_text("input").unwrap_or_default(),
    }
}

/// The English or the German text (`lang` of the request).
pub(crate) fn t<'a>(german: bool, en: &'a str, de: &'a str) -> &'a str {
    if german {
        de
    } else {
        en
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod layout_fixture;
