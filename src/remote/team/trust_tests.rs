// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the trust anchor on the pages: the "New device with access" banners, when
//! "Confirm device" is offered, "Not now" for this run only, the trust labels and
//! presentation mode.

use std::collections::BTreeMap;

use patina_link::team::{FolderId, MemberId, Rights, Role};

use super::share::{FolderView, Library, Op, RightsRow, SyncStatus};
use super::share_page::{self, Access, FormKind, Msg, RelayRow, Request};
use super::trust::{NewDevice, Trust, TrustSet};
use super::trust_page::{self, NotNow};
use crate::i18n::{fill, tr};

const TOOC: FolderId = [1; 16];
const SOD: FolderId = [2; 16];
const LAPTOP: MemberId = MemberId([5; 32]);
const PHONE: MemberId = MemberId([6; 32]);

fn folder(id: FolderId, rights: Rights, status: SyncStatus) -> FolderView {
    FolderView {
        id,
        parent: None,
        depth: 0,
        name: Some(if id == TOOC { "TOOC" } else { "SOD" }.into()),
        rights,
        status,
    }
}

/// A new device; trusted (paired) but without a key, so this device may confirm it where it
/// manages the folder and holds the key (`can_confirm` as `trust::new_devices` sets it).
fn device(folder: FolderId, member: MemberId) -> NewDevice {
    NewDevice {
        folder,
        member,
        name: "Laptop-of-Jo".into(),
        fingerprint: "a1b2 c3d4 e5f6 0718".into(),
        trust: Trust::Paired {
            name: "Jo's laptop".into(),
            fingerprint: "9999".into(),
        },
        has_key: false,
        can_confirm: folder == TOOC,
    }
}

fn unconfirmed(folder: FolderId, member: MemberId) -> NewDevice {
    NewDevice {
        trust: Trust::Unconfirmed,
        can_confirm: false,
        ..device(folder, member)
    }
}

/// A relay with TOOC (managed, key held) and SOD (read only), and the given new devices.
fn page(new_devices: Vec<NewDevice>) -> share_page::State {
    share_page::State {
        relays: vec![RelayRow {
            name: "home".into(),
            access: Access::Ready,
            busy: false,
            notice: None,
            library: Some(Library {
                folders: vec![
                    folder(TOOC, Rights::MANAGE, SyncStatus::InSync),
                    folder(SOD, Rights::READ, SyncStatus::InSync),
                ],
                items: Vec::new(),
                admin: true,
                ..Library::default()
            }),
            conflicts: Default::default(),
            rights: vec![RightsRow {
                member: LAPTOP,
                name: "Laptop-of-Jo".into(),
                short: "0505050505050505".into(),
                role: Role::Member,
                explicit: Some(Rights::READ),
                inherited: Rights::NONE,
                effective: Rights::READ,
                by_code_without_key: false,
            }],
            trust: TrustSet::default(),
            new_devices,
            first_steps: false,
        }],
        ..Default::default()
    }
}

fn shown(state: &share_page::State) -> String {
    crate::present_view::start_recording();
    let _ = share_page::sections(state);
    crate::present_view::take_shown().join("\n")
}

fn headline(name: &str, fingerprint: &str, trust: &str) -> String {
    fill(
        tr("New device with access: {who} ({trust})"),
        &[
            ("who", &format!("{name} · {fingerprint}")),
            ("trust", trust),
        ],
    )
}

fn paired_label() -> String {
    fill(tr("paired device “{name}”"), &[("name", "Jo's laptop")])
}

#[test]
fn the_banner_shows_only_for_new_devices_and_confirm_only_where_this_device_may_wrap() {
    // Nobody new: no banner, no button.
    let quiet = shown(&page(Vec::new()));
    assert!(!quiet.contains(tr("Not now")), "{quiet}");
    assert!(!quiet.contains(tr("Confirm device")), "{quiet}");
    // A new device in TOOC (managed, key held): banner with its fingerprint and the button.
    let state = page(vec![device(TOOC, LAPTOP)]);
    let text = shown(&state);
    assert!(
        text.contains(&headline(
            "Laptop-of-Jo",
            "a1b2 c3d4 e5f6 0718",
            &paired_label()
        )),
        "{text}"
    );
    assert!(text.contains(tr("Confirm device")), "{text}");
    assert!(text.contains(tr("Not now")), "{text}");
    // In SOD this device only reads: the banner, but no "Confirm device".
    let state = page(vec![device(SOD, LAPTOP)]);
    let text = shown(&state);
    assert!(text.contains(&headline(
        "Laptop-of-Jo",
        "a1b2 c3d4 e5f6 0718",
        &paired_label()
    )));
    assert!(!text.contains(tr("Confirm device")), "{text}");
    // Not confirmed end to end: the banner says to pair first, and offers no confirmation.
    let text = shown(&page(vec![unconfirmed(TOOC, LAPTOP)]));
    assert!(
        text.contains(&headline(
            "Laptop-of-Jo",
            "a1b2 c3d4 e5f6 0718",
            tr("not confirmed")
        )),
        "{text}"
    );
    assert!(!text.contains(tr("Confirm device")), "{text}");
    assert!(text.contains(tr("It gets no folder key from this device. Pair with it first (Remote access → Devices, 8-digit comparison), or ask a member who did to confirm it.")));
    let mut asked = page(vec![unconfirmed(TOOC, LAPTOP)]);
    asked.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    assert!(asked.confirm_device.is_none());
    let mut state = state;
    assert_eq!(
        state.update(Msg::AskConfirmDevice("home".into(), SOD, LAPTOP)),
        None
    );
    assert!(state.confirm_device.is_none());
}

#[test]
fn confirming_asks_to_compare_out_of_band_and_sends_only_on_the_second_click() {
    let mut state = page(vec![device(TOOC, LAPTOP)]);
    assert_eq!(
        state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP)),
        None
    );
    let text = shown(&state);
    let question = tr("Compare this fingerprint with the device's owner out of band, by phone or in person, never over the relay or a message it could change:");
    assert!(text.contains(question), "{text}");
    assert!(text.contains("a1b2 c3d4 e5f6 0718"), "{text}");
    // Cancel sends nothing.
    assert_eq!(state.update(Msg::CancelConfirmDevice), None);
    assert!(!shown(&state).contains(question));
    // Confirm sends the request once.
    state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    assert_eq!(
        state.update(Msg::ConfirmDevice),
        Some(Request::Op(
            "home".into(),
            Op::Confirm {
                folder: TOOC,
                member: LAPTOP
            }
        ))
    );
    assert_eq!(state.update(Msg::ConfirmDevice), None);
    // While a job runs, or once the device is no longer new, nothing is sent.
    state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    state.relays[0].busy = true;
    assert_eq!(state.update(Msg::ConfirmDevice), None);
    state.relays[0].busy = false;
    state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    state.relays[0].new_devices.clear();
    state.trim();
    assert!(state.confirm_device.is_none());
    assert_eq!(state.update(Msg::ConfirmDevice), None);
}

#[test]
fn not_now_hides_the_banner_for_this_run_only() {
    let mut state = page(vec![device(TOOC, LAPTOP), device(SOD, LAPTOP)]);
    state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    let request = state.update(Msg::Do(Request::NotNow {
        relay: "home".into(),
        member: LAPTOP,
    }));
    assert_eq!(
        request,
        Some(Request::NotNow {
            relay: "home".into(),
            member: LAPTOP
        })
    );
    assert!(state.confirm_device.is_none());
    // What the application keeps: hidden on that relay for that member, everywhere.
    let mut not_now = NotNow::default();
    not_now.hide("home", LAPTOP);
    let left = not_now.filter(
        "home",
        vec![
            device(TOOC, LAPTOP),
            device(SOD, LAPTOP),
            device(TOOC, PHONE),
        ],
    );
    assert_eq!(left, vec![device(TOOC, PHONE)]);
    assert_eq!(
        not_now.filter("work", vec![device(TOOC, LAPTOP)]).len(),
        1,
        "another relay is not affected"
    );
    // A removed relay is forgotten; a restart starts empty.
    not_now.retain(|relay| relay != "home");
    assert!(!not_now.hidden("home", &LAPTOP));
}

#[test]
fn not_now_in_the_running_app_lasts_until_a_new_start() {
    let dir = crate::test_dir::TempDir::new();
    let home = dir.path().join("a");
    std::fs::create_dir_all(&home).unwrap();
    let mut app = crate::test_env::app_with_config(&home);
    app.open_settings();
    app.remote_paths
        .paths
        .relays
        .push(crate::remote::paths::relays::tests::relay("home"));
    assert!(!app.library.relay.not_now_hidden("home", &LAPTOP));
    let _ = app.relay_library_request(Request::NotNow {
        relay: "home".into(),
        member: LAPTOP,
    });
    assert!(app.library.relay.not_now_hidden("home", &LAPTOP));
    assert!(!app.library.relay.not_now_hidden("home", &PHONE));
    // The page lists the relay; it stays hidden across refreshes of the page.
    app.relay_library_refresh();
    assert!(app.library.relay.not_now_hidden("home", &LAPTOP));
    // A new start begins without it.
    assert!(!super::share_app::Shares::default().not_now_hidden("home", &LAPTOP));
    // A removed relay is forgotten.
    app.remote_paths.paths.relays.clear();
    app.relay_library_refresh();
    assert!(!app.library.relay.not_now_hidden("home", &LAPTOP));
}

#[test]
fn trust_labels_and_presentation_mode() {
    let paired = Trust::Paired {
        name: "Phone-of-Jo".into(),
        fingerprint: "1234".into(),
    };
    let confirmed = Trust::Vouched {
        by: PHONE,
        by_name: "Desk-of-Kim".into(),
    };
    assert_eq!(trust_page::label(&Trust::ThisDevice), tr("this device"));
    assert_eq!(
        trust_page::label(&paired),
        fill(tr("paired device “{name}”"), &[("name", "Phone-of-Jo")])
    );
    assert_eq!(
        trust_page::label(&confirmed),
        fill(tr("confirmed by {who}"), &[("who", "Desk-of-Kim")])
    );
    assert_eq!(trust_page::label(&Trust::Unconfirmed), tr("not confirmed"));
    // The rights editor shows the trust state next to the short fingerprint, and an admin
    // who trusts nobody yet gets the first steps.
    let mut state = page(vec![device(TOOC, LAPTOP)]);
    state.relays[0].first_steps = true;
    state.form = Some(share_page::Form {
        relay: "home".into(),
        folder: Some(TOOC),
        kind: FormKind::Rights,
    });
    let plain = shown(&state);
    assert!(plain.contains(tr("not confirmed")), "{plain}");
    assert!(plain.contains("0505050505050505"), "{plain}");
    let hint = tr("To share with others, pair your other devices or your colleagues' devices (Remote access → Devices, 8-digit comparison), then confirm them here.");
    assert!(plain.contains(hint), "{plain}");
    state.relays[0].first_steps = false;
    assert!(!shown(&state).contains(hint));
    state.update(Msg::AskConfirmDevice("home".into(), TOOC, LAPTOP));
    let plain = shown(&state);
    for secret in ["Laptop-of-Jo", "a1b2 c3d4 e5f6 0718", "Jo's laptop"] {
        assert!(plain.contains(secret), "{secret}: {plain}");
    }
    // Presentation mode: names, fingerprints and the pairing's or confirming member's name
    // are hidden.
    let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let presenting = shown(&state);
    state.update(Msg::CancelConfirmDevice);
    let banner = shown(&state);
    let labels = [trust_page::label(&paired), trust_page::label(&confirmed)];
    let masked_device = fill(tr("Device {n}"), &[("n", "1")]);
    crate::present_view::set(None);
    for secret in [
        "Laptop-of-Jo",
        "a1b2 c3d4 e5f6 0718",
        "0505050505050505",
        "Jo's laptop",
    ] {
        assert!(!presenting.contains(secret), "{secret}: {presenting}");
        assert!(!banner.contains(secret), "{secret}: {banner}");
    }
    assert!(!labels[0].contains("Phone-of-Jo") && !labels[1].contains("Desk-of-Kim"));
    let masked_paired = fill(tr("paired device “{name}”"), &[("name", "…")]);
    assert!(
        banner.contains(&headline(&masked_device, "••••••••", &masked_paired)),
        "{banner}"
    );
}

#[test]
fn the_management_devices_list_shows_the_trust_state_and_keeps_the_admin_code_badge() {
    use patina_link::team::wire::Membership;
    use patina_link::team::{Features, Status};

    use super::page;
    use super::view::{MemberRow, Snapshot};
    let member = |id: MemberId, name: &str, me: bool, by_code: bool| MemberRow {
        id,
        short: id.short(),
        name: name.into(),
        role: if by_code { Role::Admin } else { Role::Member },
        status: Status::Active,
        features: None,
        effective: Features::ALL,
        me,
        by_code,
        storage_key: true,
    };
    let me = MemberId([1; 32]);
    let operator = MemberId([7; 32]);
    let snap = Snapshot {
        known: true,
        team: true,
        role: Some(Role::Admin),
        membership: Some(Membership::Active),
        members: vec![
            member(me, "", true, false),
            member(LAPTOP, "Laptop-of-Jo", false, false),
            member(PHONE, "Phone-of-Jo", false, false),
            member(operator, "", false, true),
        ],
        trust: Some(TrustSet::default()),
        ..Snapshot::default()
    };
    let state = page::State {
        open: Some("home".into()),
        snapshots: BTreeMap::from([("home".to_owned(), snap)]),
        ..Default::default()
    };
    let shown = || {
        crate::present_view::start_recording();
        let _ = page::section_of(&state);
        crate::present_view::take_shown().join("\n")
    };
    let plain = shown();
    for expected in [
        tr("not confirmed").to_owned(),
        tr("Made admin with the relay's admin code: the relay's operator can do this.").to_owned(),
        LAPTOP.short(),
    ] {
        assert!(plain.contains(&expected), "{expected}: {plain}");
    }
    // "this device" only once for the own row (no second trust label).
    let own = plain
        .lines()
        .find(|l| l.contains(&me.short()))
        .unwrap_or_default();
    assert_eq!(own.matches(tr("this device")).count(), 1, "{own}");
    let masker = crate::present::Masker::new(&[], &[], vec![], vec![]);
    crate::present_view::set(Some(std::rc::Rc::new(masker)));
    let presenting = shown();
    crate::present_view::set(None);
    for secret in ["Laptop-of-Jo", "Phone-of-Jo"] {
        assert!(!presenting.contains(secret), "{secret}: {presenting}");
    }
    assert!(!presenting.contains(&LAPTOP.short()), "{presenting}");
    assert!(presenting.contains(tr("not confirmed")), "{presenting}");
    // Before the trust set is known, no label is guessed.
    let mut state = state;
    if let Some(snap) = state.snapshots.get_mut("home") {
        snap.trust = None;
    }
    assert!(!shown_of(&state).contains(tr("not confirmed")));
}

fn shown_of(state: &super::page::State) -> String {
    crate::present_view::start_recording();
    let _ = super::page::section_of(state);
    crate::present_view::take_shown().join("\n")
}
