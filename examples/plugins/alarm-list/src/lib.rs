// SPDX-License-Identifier: MIT OR Apache-2.0
//! Example plugin "alarm-list": the open alarms of a monitoring server in a sidebar, with a
//! filter editor (plugin API 4). It is meant as a template for real plugins: copy the folder,
//! change [`SERVER`], the manifest and `alarms.rs`, and keep the rest.
//!
//! The flow:
//!
//! - `start` (once after loading), the timer `poll` and the palette command `refresh` fetch the
//!   list from the server: one HTTPS request that Patina makes (with the token from the keyring,
//!   gzip and the manifest's limits of 32 MiB and 90 seconds). The `fetched` call keeps the list
//!   in the store, sets the element in the header, shows a notice for new critical alarms and
//!   (re)starts the timer with the interval of the settings.
//! - The sidebar `alarms` shows the list from the store: a table that Patina sorts, filters,
//!   groups and scrolls. Its row actions open a pane to the host or put a command into the input
//!   line; "Fetch now" fetches the list again for the sidebar.
//! - The sidebar `filters` is the filter editor (a form). "Apply" keeps the filters in the store,
//!   shows the list and sets the header for the new filters. "Export…" and "Import…" save and
//!   open the filters as a JSON file through Patina's dialog.
//!
//! - API 4 adds to Patina's own interface: an entry in the header bar with the time of the last
//!   fetch (right `status.bar`), a card on host names in panes with the host's open alarms
//!   (right `hover.host`) and an entry in the context menu of host names (right `menu.host`).
//!   The sidebar shows tiles and rows that unfold in place; the header element has counters.
//!
//! What is kept in the store: the filters ([`FILTERS_KEY`]), the last list ([`CACHE`]) and the
//! ids of the critical alarms already seen ([`SEEN`]), so a restart of Patina does not announce
//! them again.

mod alarms;
mod filters;
mod view;

use std::collections::BTreeSet;

use patina_plugin_sdk::display::{Level, Notice};
use patina_plugin_sdk::panel::PanelEvent;
use patina_plugin_sdk::{store, Action, Call, Fetch, FileResult, Request, Response};

use alarms::{Alarm, Cache, Severity};
use filters::FilterSet;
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
/// The suggested name of an export, and the largest file an import takes.
const EXPORT_NAME: &str = "alarm-filters.json";
const MAX_IMPORT: u64 = 1 << 20;

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Start | Call::Timer(TIMER) | Call::Command(REFRESH) => fetch(request),
        // The list fetched for the sidebar ("Fetch now"): a new table, nothing else (a sidebar's
        // answer carries only its tree and sidebar actions).
        Call::Fetched("panel") => {
            let cache = keep(request);
            Response::panel(view::list(&cache, &load_filters(), &context(request)))
        }
        Call::Fetched(_) => background(request),
        Call::Panel(LIST) => list_event(request),
        Call::Panel(FILTERS) => filters_event(request),
        Call::File(result) => file(request, result),
        Call::Menu(HOST_MENU) => host_menu(request),
        Call::Hover(host) => {
            let cx = context(request);
            let cache = load_cache();
            let alarms = view::of_host(&cache, &load_filters(), host, cx.now);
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
    let filters = load_filters();
    let cx = context(request);
    let mut actions = vec![Action::Header(Some(view::header(&cache, &filters, &cx)))];
    let fresh = fresh_critical(&cache, &filters, cx.now);
    if !fresh.is_empty() {
        actions.push(Action::Notice(view::notice(&fresh, cx.german)));
    }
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
    let count = view::of_host(&load_cache(), &load_filters(), host, cx.now).len();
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

/// The critical alarms the filters let through that were not open at the last fetch. Remembers
/// the critical alarms that are open now (all of them: a filter changed later does not make old
/// alarms new).
fn fresh_critical<'a>(cache: &'a Cache, filters: &FilterSet, now: u64) -> Vec<&'a Alarm> {
    if cache.error.is_some() {
        return Vec::new();
    }
    let seen: BTreeSet<String> = store::get_json(SEEN).ok().flatten().unwrap_or_default();
    let critical: BTreeSet<&str> = cache
        .alarms
        .iter()
        .filter(|alarm| alarm.severity == Severity::Critical)
        .map(|alarm| alarm.id.as_str())
        .collect();
    let _ = store::set_json(SEEN, &critical);
    view::shown(&cache.alarms, filters, now)
        .into_iter()
        .filter(|alarm| alarm.severity == Severity::Critical && !seen.contains(&alarm.id))
        .collect()
}

/// An event in the sidebar "alarms".
fn list_event(request: &Request) -> Response {
    match request.panel_event() {
        Some(PanelEvent::Click { id }) if id == view::FETCH => fetch(request),
        Some(PanelEvent::Click { id }) if id == view::EDIT => {
            Response::empty().with_actions(vec![Action::OpenPanel {
                id: FILTERS.to_owned(),
            }])
        }
        Some(PanelEvent::RowAction { row, action, .. }) => row_action(request, &row, &action),
        // Patina shows the selected row's details by itself.
        Some(PanelEvent::Select { .. }) => Response::empty(),
        // Opened, or "Read again" (F5).
        _ => Response::panel(view::list(
            &load_cache(),
            &load_filters(),
            &context(request),
        )),
    }
}

fn row_action(request: &Request, row: &str, action: &str) -> Response {
    let cache = load_cache();
    let cx = context(request);
    let Some(alarm) = cache.alarms.iter().find(|alarm| alarm.id == row) else {
        // Gone since the table was drawn: show the list as it is now.
        return Response::panel(view::list(&cache, &load_filters(), &cx));
    };
    let act = match action {
        view::OPEN_HOST if view::host_ok(&alarm.host) => Action::OpenHost {
            name: alarm.host.clone(),
            user: view::user_ok(cx.user).then(|| cx.user.to_owned()),
            connect: None,
            target: None,
            live: false,
        },
        view::TO_INPUT => match view::input_line(cx.input, alarm) {
            Some(text) => Action::Input { text },
            None => return Response::empty(),
        },
        _ => return Response::empty(),
    };
    Response::empty().with_actions(vec![act])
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
        let header = view::header(&load_cache(), &filters, &context(request));
        return Response::panel(view::filters(&filters, german)).with_actions(vec![
            Action::OpenPanel {
                id: LIST.to_owned(),
            },
            Action::Header(Some(header)),
        ]);
    }
    match request.panel_event() {
        // The user's click is the reason for the dialog; they confirm the file there.
        Some(PanelEvent::Click { id }) if id == view::EXPORT => {
            Response::save_text(EXPORT_NAME, &load_filters().export(), None)
        }
        Some(PanelEvent::Click { id }) if id == view::IMPORT => {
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
