// SPDX-License-Identifier: GPL-3.0-or-later
//! The Secrets page (mockup 04), built from the blocks of `ui/`:
//!
//! * header: the status pill ("Vault unlocked · locks in 8 min") and "Lock";
//! * locked: the unlock card (password, key file, recovery code, quick unlock);
//! * unlocked: the protection bar (key derivation, cipher, factors, measured unlock time), the
//!   table of secrets with its "…" menu, the editor, the health check and the access log, and
//!   at the side the password managers ("Sources") and "Scripts" (the level for every script
//!   access and the last accesses).
//!
//! The page keeps no state of its own: [`State`] holds what was typed and chosen, [`Shown`] what
//! the application tells. Presentation mode masks every name, user and place through the label
//! (`present_view::text`) and the fields; a value is never revealed then.
//!
//! The level for scripts and the removal of a KeePass file wait in the confirm bar of the
//! settings dialog ("Apply"); a destructive vault step (delete a secret) asks on its own.

use iced::widget::{column, container, row, space};
use iced::{Alignment, Element, Length};
use patina_settings::Value;

use crate::focus::{self, Spec};
use crate::i18n::{fill, tr};
use crate::modules::secrets::settings::{
    approval_label, Busy, Editor, Field, Msg, Phase, Row, State, Typed, UnreadableFile,
    KEY_FILE_FIELD, NAME_FIELD, NOTE_FIELD, PASSWORD_FIELD, RECOVERY_FIELD, RENAME_FIELD,
    USED_FIELD, USER_FIELD, VALUE_FIELD,
};
use crate::modules::secrets::sources::page as src;
use crate::modules::secrets::sources::SourceKind;
use crate::modules::secrets::vault::Approval;
use crate::modules::secrets::vault2::FactorKind;
use crate::modules::secrets::vaultui::dialogs::{
    self, cipher_name, memory_text, seconds_text, Open,
};
use crate::modules::secrets::vaultui::extras;
use crate::modules::secrets::vaultui::lock::page::quick_label;
use crate::settings_app::items;
use crate::settings_app::page::View;
use crate::settings_pages as pages;
use crate::settings_ui::Message;
use crate::ui::{self, Hue, Kind, Name, Severity};

const SCRIPT_KEY: &str = "secrets.script_access";

// ----- small building blocks -------------------------------------------------------------------

pub(crate) fn send(msg: Msg) -> Message {
    Message::Secrets(msg)
}

pub(crate) fn from_sources(msg: src::Msg) -> Msg {
    Msg::Sources(msg)
}

/// A button in the keyboard focus; `None` disables it.
pub(crate) fn press<'a>(label: &str, kind: Kind, msg: Option<Msg>) -> Element<'a, Message> {
    let message = msg.map(send);
    focus::control(
        ui::button_of(label.to_owned(), kind).on_press_maybe(message.clone()),
        Spec::press(message),
        ui::tokens().radius.l,
    )
}

/// A text link in the accent colour, in the keyboard focus.
pub(crate) fn link<'a>(label: &str, msg: Msg) -> Element<'a, Message> {
    let message = send(msg);
    focus::control(
        ui::link(label.to_owned(), message.clone()),
        Spec::press(Some(message)),
        ui::tokens().radius.s,
    )
}

/// [`press`] with an icon before the label.
pub(crate) fn press_icon<'a>(
    name: Name,
    label: &str,
    kind: Kind,
    msg: Option<Msg>,
) -> Element<'a, Message> {
    let message = msg.map(send);
    focus::control(
        ui::button_icon(name, label.to_owned(), kind).on_press_maybe(message.clone()),
        Spec::press(message),
        ui::tokens().radius.l,
    )
}

/// An icon-only button in the keyboard focus (its `help` is the tooltip).
pub(crate) fn tool<'a>(name: Name, help: &str, msg: Option<Msg>) -> Element<'a, Message> {
    let message = msg.map(send);
    focus::control(
        ui::icon_button(name, help.to_owned(), Kind::Ghost, message.clone()),
        Spec::press(message),
        ui::tokens().radius.l,
    )
}

/// A text field: dots while `hidden`, else masked by presentation mode like every input.
pub(crate) fn input<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    hidden: bool,
    on_input: impl Fn(String) -> Msg + 'a,
    submit: Option<Msg>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let widget = if hidden {
        crate::present_view::secret_input(placeholder, value, true)
    } else {
        crate::present_view::text_input(placeholder, value)
    };
    let mut widget = widget
        .id(id)
        .on_input(move |text| send(on_input(text)))
        .size(look.font.body)
        .padding([look.space.m, look.space.l])
        .width(Length::Fill)
        .style(ui::input_style(look.radius.l));
    if let Some(submit) = submit {
        widget = widget.on_submit(send(submit));
    }
    focus::control(widget, Spec::text(id.into()), look.radius.l)
}

/// A field of the page ([`Field`]); the text is kept as [`Typed`] (wiped when replaced).
fn field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    hidden: bool,
    which: Field,
    submit: Option<Msg>,
) -> Element<'a, Message> {
    input(
        id,
        placeholder,
        value,
        hidden,
        move |text| Msg::Input(which, Typed::new(text)),
        submit,
    )
}

/// A name above a control, with an optional line of help below.
pub(crate) fn labeled<'a>(
    name: &str,
    control: Element<'a, Message>,
    help: Option<&str>,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let mut col = column![
        ui::label(name.to_owned(), look.font.small, look.c.muted),
        control
    ]
    .spacing(look.space.xs)
    .width(Length::Fill);
    if let Some(help) = help {
        col = col.push(ui::label(help.to_owned(), look.font.small, look.c.muted));
    }
    col.into()
}

pub(crate) fn muted<'a>(text: impl Into<String>) -> Element<'a, Message> {
    let look = ui::tokens();
    ui::label(text, look.font.small, look.c.muted).into()
}

pub(crate) fn notice<'a>(severity: Severity, text: impl Into<String>) -> Element<'a, Message> {
    ui::Notice::new(severity, text).into()
}

/// The outcome of the last step.
pub(crate) fn result_line<'a>(result: &Option<(String, bool)>) -> Option<Element<'a, Message>> {
    result.as_ref().map(|(text, error)| {
        notice(
            if *error {
                Severity::Error
            } else {
                Severity::Success
            },
            text.clone(),
        )
    })
}

pub(crate) fn divider<'a>() -> Element<'a, Message> {
    let c = ui::tokens().c.divider;
    container(space::horizontal())
        .width(Length::Fill)
        .height(1)
        .style(ui::boxed(c, c, 0.0, 0.0))
        .into()
}

fn open(which: Open) -> Msg {
    Msg::Dialog(dialogs::Msg::Open(which))
}

pub(crate) fn access_of(level: Approval) -> ui::Access {
    match level {
        Approval::Free => ui::Access::Free,
        Approval::Confirm => ui::Access::Confirm,
        Approval::ConfirmTouch => ui::Access::Touch,
        Approval::Blocked => ui::Access::Blocked,
    }
}

// ----- header --------------------------------------------------------------------------------------

/// What stands at the right of the page title: the status pill and "Lock".
pub fn header_action<'a>(state: &State) -> Option<Element<'a, Message>> {
    let look = ui::tokens();
    let (text, hue) = match state.shown.phase {
        Phase::Unavailable => return None,
        Phase::NoVault if state.shown.legacy.is_some() => (
            tr("Vault of the earlier version found").to_owned(),
            Hue::Info,
        ),
        Phase::NoVault => (tr("No vault yet").to_owned(), Hue::Neutral),
        Phase::Unreadable => (tr("Vault not readable").to_owned(), Hue::Warning),
        Phase::Locked => (tr("Vault locked").to_owned(), Hue::Warning),
        Phase::Unlocked => (
            match state.shown.info.minutes_left {
                Some(minutes) => fill(
                    tr("Vault unlocked · locks in {minutes} min"),
                    &[("minutes", &minutes.to_string())],
                ),
                None => tr("Vault unlocked").to_owned(),
            },
            Hue::Success,
        ),
    };
    let mut line = row![ui::status_pill(text, hue)]
        .spacing(look.space.m)
        .align_y(Alignment::Center);
    if state.shown.phase == Phase::Unlocked {
        line = line.push(press_icon(
            Name::Lock,
            tr("Lock"),
            Kind::Secondary,
            Some(Msg::Lock),
        ));
    }
    Some(line.into())
}

// ----- locked and no vault ------------------------------------------------------------------------

fn unlock_card(state: &State) -> Element<'_, Message> {
    let look = ui::tokens();
    let busy = state.busy == Some(Busy::Unlocking);
    let ready = !busy && (!state.password.is_empty() || !state.key_file.trim().is_empty());
    let mut body = column![row![
        field(
            PASSWORD_FIELD,
            tr("Vault password"),
            state.password.as_str(),
            true,
            Field::Password,
            ready.then_some(Msg::Unlock),
        ),
        press(
            if busy {
                tr("Unlocking…")
            } else {
                tr("Unlock")
            },
            Kind::Primary,
            ready.then_some(Msg::Unlock),
        ),
    ]
    .spacing(look.space.m)
    .align_y(Alignment::Center)]
    .spacing(look.space.m);
    if busy {
        body = body.push(muted(tr(
            "Working … If your security key blinks, touch it.",
        )));
    }
    if let Some((mode, minutes)) = state.shown.quick {
        body = body.push(press_icon(
            Name::Unlock,
            &fill(
                tr("Quick unlock · {mode} · {minutes} min left"),
                &[
                    ("mode", quick_label(mode)),
                    ("minutes", &minutes.to_string()),
                ],
            ),
            Kind::Secondary,
            (!busy).then_some(Msg::QuickUnlock),
        ));
    }
    body = body.push(link(
        if state.options {
            tr("Fewer options")
        } else {
            tr("Key file or recovery code …")
        },
        Msg::Options(!state.options),
    ));
    if state.options {
        let recovery_ready = !busy && !state.recovery.is_empty();
        body = body
            .push(labeled(
                tr("Key file (optional)"),
                field(
                    KEY_FILE_FIELD,
                    "/home/ops/vault.key",
                    &state.key_file,
                    false,
                    Field::KeyFile,
                    ready.then_some(Msg::Unlock),
                ),
                None,
            ))
            .push(labeled(
                tr("Recovery code"),
                row![
                    field(
                        RECOVERY_FIELD,
                        "",
                        state.recovery.as_str(),
                        true,
                        Field::Recovery,
                        recovery_ready.then_some(Msg::UnlockRecovery),
                    ),
                    press(
                        tr("Unlock with the code"),
                        Kind::Secondary,
                        recovery_ready.then_some(Msg::UnlockRecovery),
                    ),
                ]
                .spacing(look.space.m)
                .align_y(Alignment::Center)
                .into(),
                None,
            ));
    }
    ui::Card::new(body)
        .title(tr("Unlock the vault"))
        .subtitle(tr(
            "The vault is locked. Its password opens it; with a security key, touch the key when it blinks.",
        ))
        .into()
}

fn no_vault_card<'a>() -> Element<'a, Message> {
    ui::EmptyState::new(Name::Key, tr("No vault yet"))
        .hint(tr(
            "Patina Secrets keeps passwords and tokens in one encrypted vault on this computer. Scripts get them with “patina secret”, the password filler offers them at password prompts, and presentation mode masks their values on the screen.",
        ))
        .action(press(
            tr("Create vault …"),
            Kind::Primary,
            Some(open(Open::Create)),
        ))
        .into()
}

/// A vault file that is there but cannot be read: never the "no vault" page. Nothing here
/// changes the file: a new vault is offered only next to a damaged file of 3.0 (another
/// name), and a restore keeps the damaged file under a new name.
fn unreadable_notice(file: &UnreadableFile) -> Element<'_, Message> {
    let look = ui::tokens();
    let (text, actions) = if file.legacy {
        (
            tr("{path}\nThis is the vault file of the earlier version. It is damaged, cut off or cannot be read. Patina did not change it and will not. A new vault can be made next to it; the old file stays where it is."),
            press(
                tr("Create a new vault …"),
                Kind::Secondary,
                Some(open(Open::Create)),
            ),
        )
    } else {
        (
            tr("{path}\nThis file is damaged, cut off, no regular file, or you may not read it. Patina did not change it, and no new vault is made over it. Restore a backup (the file is kept under a new name), or move the file away yourself."),
            press(
                tr("Restore a backup …"),
                Kind::Secondary,
                Some(open(Open::Restore)),
            ),
        )
    };
    ui::Notice::new(Severity::Warning, fill(text, &[("path", &file.path)]))
        .title(tr("Vault found, but it cannot be read"))
        .action(row![actions].spacing(look.space.m))
        .into()
}

// ----- protection bar -----------------------------------------------------------------------------

fn protection_card(state: &State) -> Element<'_, Message> {
    let look = ui::tokens();
    let info = &state.shown.info;
    let mut chips: Vec<Element<'_, Message>> = Vec::new();
    if let Some(kdf) = info.kdf {
        chips.push(ui::badge(
            fill(
                tr("Argon2id · {memory} × {passes}"),
                &[
                    ("memory", &memory_text(kdf.mem_kib)),
                    ("passes", &kdf.passes.to_string()),
                ],
            ),
            Hue::Info,
        ));
    }
    if let Some(cipher) = info.cipher {
        chips.push(ui::badge(cipher_name(cipher), Hue::Info));
    }
    for factor in &info.factors {
        let kind = match factor.kind {
            FactorKind::Fido2HmacSecret => tr("Security key"),
            FactorKind::KeyFile => tr("Key file"),
        };
        chips.push(ui::badge(
            if factor.label.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind} · {}", factor.label)
            },
            Hue::Purple,
        ));
    }
    chips.push(if info.recovery {
        ui::badge(tr("Recovery code"), Hue::Success)
    } else {
        ui::badge(tr("No recovery code"), Hue::Warning)
    });
    chips.push(ui::badge(
        match info.unlock {
            Some(time) => fill(tr("Unlock {time}"), &[("time", &seconds_text(time))]),
            None => tr("Unlock: measuring …").to_owned(),
        },
        Hue::Neutral,
    ));
    // Honest: the vault is symmetric only (Argon2id and 256-bit AEAD keys), no public-key part.
    chips.push(ui::badge(
        tr("Quantum-resistant symmetric encryption"),
        Hue::Success,
    ));
    let links = row![
        link(tr("Change parameters …"), open(Open::Params)),
        link(tr("Password …"), open(Open::Password)),
        link(tr("Security keys …"), open(Open::Factors)),
        link(tr("Recovery code …"), open(Open::Recovery)),
        link(tr("New key …"), open(Open::NewKey)),
        link(tr("Backup …"), open(Open::Backup)),
        link(tr("Restore …"), open(Open::Restore)),
    ]
    .spacing(look.space.m)
    .wrap();
    let mut body = column![row(chips).spacing(look.space.s).wrap(), links].spacing(look.space.m);
    if info.counter_missing {
        body = body.push(notice(
            Severity::Warning,
            tr("No keyring on this computer holds the counter that tells an old copy of the vault from the current one. Protection against an old copy is weaker."),
        ));
    }
    if info.memory_weak {
        body = body.push(notice(
            Severity::Warning,
            tr("The key could not be fully protected in memory (locked pages, no core dumps). It may reach swap or a crash dump on this computer."),
        ));
    }
    ui::Card::new(body).title(tr("Protection")).into()
}

// ----- the vault secret's questions ----------------------------------------------------------

/// What belongs to a vault secret below its details: the question before its value is shown,
/// its "…" menu, the rename form and the question before it is deleted (the detail area of the
/// entries table shows them for the chosen secret).
pub(crate) fn secret_extras<'a>(state: &'a State, item: &'a Row) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let mut parts = column![].spacing(look.space.s);
    if state.reveal_ask.as_deref() == Some(item.name.as_str()) {
        let touch = if item.approval == Approval::ConfirmTouch {
            format!(" {}", tr("Touch your security key afterwards."))
        } else {
            String::new()
        };
        parts = parts.push(
            row![
                ui::label(
                    format!(
                        "{}{touch}",
                        fill(tr("Show the value of “{name}”?"), &[("name", &item.name)])
                    ),
                    look.font.body,
                    c.text
                )
                .width(Length::Fill),
                press(tr("Cancel"), Kind::Secondary, Some(Msg::CancelReveal)),
                press(tr("Show"), Kind::Primary, Some(Msg::ConfirmReveal)),
            ]
            .spacing(look.space.m)
            .align_y(Alignment::Center),
        );
    }
    if state.menu.as_deref() == Some(item.name.as_str()) {
        parts = parts.push(menu_line(item));
    }
    if let Some(rename) = state
        .rename
        .as_ref()
        .filter(|rename| rename.from == item.name)
    {
        let mut form = column![row![
            input(
                RENAME_FIELD,
                tr("New name"),
                &rename.to,
                false,
                |text| Msg::Input(Field::Rename, Typed::new(text)),
                Some(Msg::Rename),
            ),
            press(tr("Cancel"), Kind::Secondary, Some(Msg::CancelRename)),
            press(tr("Rename"), Kind::Primary, Some(Msg::Rename)),
        ]
        .spacing(look.space.m)
        .align_y(Alignment::Center)]
        .spacing(look.space.xs);
        if let Some(error) = &rename.error {
            form = form.push(notice(Severity::Error, error.clone()));
        }
        parts = parts.push(form);
    }
    if state.confirm.as_deref() == Some(item.name.as_str()) {
        parts = parts.push(
            row![
                ui::label(
                    fill(
                        tr("Delete the secret “{name}”? It cannot be brought back."),
                        &[("name", &item.name)]
                    ),
                    look.font.body,
                    c.text
                )
                .width(Length::Fill),
                press(tr("Cancel"), Kind::Secondary, Some(Msg::CancelDelete)),
                press(tr("Delete"), Kind::Danger, Some(Msg::Delete)),
            ]
            .spacing(look.space.m)
            .align_y(Alignment::Center),
        );
    }
    parts.into()
}

/// The "…" menu of a row: edit, copy (cleared from the clipboard after a while), rename,
/// rotate, delete.
pub(crate) fn menu_line<'a>(item: &Row) -> Element<'a, Message> {
    let look = ui::tokens();
    let name = &item.name;
    row![
        press_icon(
            Name::Pencil,
            tr("Edit"),
            Kind::Secondary,
            Some(Msg::Edit(name.clone()))
        ),
        press_icon(
            Name::Copy,
            tr("Copy"),
            Kind::Secondary,
            Some(Msg::Copy(name.clone()))
        ),
        press(
            tr("Rename"),
            Kind::Secondary,
            Some(Msg::StartRename(name.clone()))
        ),
        press_icon(
            Name::Refresh,
            tr("Rotate"),
            Kind::Secondary,
            Some(Msg::Rotate(name.clone()))
        ),
        press_icon(
            Name::Trash,
            tr("Delete"),
            Kind::Danger,
            Some(Msg::AskDelete(name.clone()))
        ),
    ]
    .spacing(look.space.s)
    .wrap()
    .into()
}

// ----- the editor ---------------------------------------------------------------------------------

fn levels() -> Vec<(Approval, String)> {
    Approval::ALL
        .iter()
        .map(|level| (*level, approval_label(*level).to_owned()))
        .collect()
}

fn editor_card<'a>(state: &'a State, editor: &'a Editor) -> Element<'a, Message> {
    let look = ui::tokens();
    let presenting = crate::present_view::active();
    let show = editor.show && !presenting;
    let mut body = column![].spacing(look.space.m);
    body = body.push(labeled(
        tr("Name"),
        field(
            NAME_FIELD,
            "db-backup",
            &editor.name,
            false,
            Field::Name,
            None,
        ),
        None,
    ));
    let value = row![
        field(
            VALUE_FIELD,
            "",
            editor.value.as_str(),
            !show,
            Field::Value,
            None
        ),
        tool(
            if show { Name::EyeOff } else { Name::Eye },
            if show {
                tr("Hide the value")
            } else {
                tr("Show the value")
            },
            (!presenting).then_some(Msg::ShowValue(!editor.show)),
        ),
        extras::generator_button(),
    ]
    .spacing(look.space.s)
    .align_y(Alignment::Center);
    body = body.push(labeled(
        tr("Value"),
        value.into(),
        editor
            .rotated
            .then(|| tr("A new value. Put it where the old one is used, then save.")),
    ));
    if let Some(popover) = extras::generator_popover(&state.extras, &state.shown) {
        body = body.push(popover);
    }
    body = body
        .push(labeled(
            tr("User (optional)"),
            field(
                USER_FIELD,
                "",
                editor.user.as_str(),
                false,
                Field::User,
                None,
            ),
            None,
        ))
        .push(labeled(
            tr("Used by (optional)"),
            field(
                USED_FIELD,
                "admin@db.example.com, backup job",
                editor.used_in.as_str(),
                false,
                Field::UsedIn,
                None,
            ),
            Some(tr(
                "Hosts as user@host (separated by commas): the password filler offers the secret at their password prompts.",
            )),
        ))
        .push(labeled(
            tr("Note (optional)"),
            field(
                NOTE_FIELD,
                "",
                editor.note.as_str(),
                false,
                Field::Note,
                None,
            ),
            None,
        ))
        .push(labeled(
            tr("Change after"),
            extras::rotation_field(editor.note.as_str(), state.shown.extras.rotation_days),
            None,
        ))
        .push(labeled(
            tr("Scripts"),
            pages::segmented_of(levels(), editor.approval, |level| {
                send(Msg::Approval(level))
            }),
            Some(tr(
                "How a script gets this secret: freely, after you agree, after you agree and touch the security key, or never.",
            )),
        ));
    if let Some(error) = &editor.error {
        body = body.push(notice(Severity::Error, error.clone()));
    }
    body = body.push(
        row![
            press(tr("Save"), Kind::Primary, Some(Msg::Save)),
            press(tr("Cancel"), Kind::Secondary, Some(Msg::CancelEdit)),
        ]
        .spacing(look.space.m),
    );
    ui::Card::new(body)
        .title(if editor.original.is_some() {
            tr("Edit secret")
        } else {
            tr("New secret")
        })
        .into()
}

// ----- sources ------------------------------------------------------------------------------------

/// The unlock form of a KeePass file or Bitwarden (opened from its chip in the entries table).
pub(crate) fn unlock_form<'a>(
    state: &'a State,
    source: &'a src::SourceRow,
) -> Element<'a, Message> {
    let look = ui::tokens();
    let s = &state.sources;
    let master = matches!(source.kind, SourceKind::Bitwarden);
    let mut parts = column![ui::label(
        fill(tr("Unlock {name}"), &[("name", &source.title)]),
        look.font.body,
        look.c.text
    )
    .font(crate::fonts::UI_MEDIUM)]
    .spacing(look.space.m);
    parts = parts.push(labeled(
        if master {
            tr("Master password")
        } else {
            tr("Password")
        },
        input(
            src::PASSWORD_FIELD,
            "",
            s.password.as_str(),
            true,
            |text| from_sources(src::Msg::Input(src::Field::Password, Typed::new(text))),
            Some(from_sources(src::Msg::Unlock)),
        ),
        None,
    ));
    if source.kind == SourceKind::Kdbx {
        parts = parts.push(labeled(
            tr("Key file (optional)"),
            input(
                src::KEY_FILE_FIELD,
                "/home/ops/work.keyx",
                &s.key_file,
                false,
                |text| from_sources(src::Msg::Input(src::Field::KeyFile, Typed::new(text))),
                Some(from_sources(src::Msg::Unlock)),
            ),
            None,
        ));
    }
    parts = parts.push(
        row![
            press(
                tr("Unlock"),
                Kind::Primary,
                Some(from_sources(src::Msg::Unlock))
            ),
            press(
                tr("Cancel"),
                Kind::Secondary,
                Some(from_sources(src::Msg::CancelUnlock))
            ),
        ]
        .spacing(look.space.m),
    );
    container(parts)
        .padding(look.space.l)
        .width(Length::Fill)
        .style(ui::boxed(look.c.raised, look.c.border, 1.0, look.radius.l))
        .into()
}

/// The form that adds a KeePass file ("+ Source").
pub(crate) fn add_form(state: &State) -> Element<'_, Message> {
    let look = ui::tokens();
    let s = &state.sources;
    column![
        labeled(
            tr("KeePass file (.kdbx)"),
            input(
                src::ADD_PATH_FIELD,
                "/home/ops/work.kdbx",
                &s.add_path,
                false,
                |text| from_sources(src::Msg::Input(src::Field::AddPath, Typed::new(text))),
                None,
            ),
            None,
        ),
        labeled(
            tr("Key file (optional)"),
            input(
                src::ADD_KEY_FILE_FIELD,
                "/home/ops/work.keyx",
                &s.add_key_file,
                false,
                |text| from_sources(src::Msg::Input(src::Field::AddKeyFile, Typed::new(text))),
                None,
            ),
            None,
        ),
        labeled(
            tr("Password"),
            input(
                src::ADD_PASSWORD_FIELD,
                "",
                s.add_password.as_str(),
                true,
                |text| from_sources(src::Msg::Input(src::Field::AddPassword, Typed::new(text))),
                Some(from_sources(src::Msg::Add)),
            ),
            Some(tr("Patina remembers the paths, never the password.")),
        ),
        row![
            press(
                tr("Add and unlock"),
                Kind::Primary,
                Some(from_sources(src::Msg::Add))
            ),
            press(
                tr("Cancel"),
                Kind::Secondary,
                Some(from_sources(src::Msg::CancelAdd))
            ),
        ]
        .spacing(look.space.m),
    ]
    .spacing(look.space.m)
    .into()
}

// ----- scripts ------------------------------------------------------------------------------------

fn scripts_card<'a>(state: &'a State, v: &View<'a>) -> Element<'a, Message> {
    let look = ui::tokens();
    let c = &look.c;
    let current = v.settings.secrets.script_access;
    let unlocked = state.shown.phase == Phase::Unlocked;
    let name = v.schema.item(SCRIPT_KEY).map_or_else(
        || tr("Access for scripts").to_owned(),
        |item| v.catalog.shown(&item.title),
    );
    let control = pages::segmented_of(levels(), current, move |level| {
        // Looser only with the vault unlocked: whoever sits at a locked Patina may make it
        // stricter, not open it for scripts (the application checks it again).
        if level < current && !unlocked {
            send(Msg::Sources(src::Msg::LevelRefused))
        } else {
            Message::Item(items::Msg::Set(
                SCRIPT_KEY,
                Value::Text(level.id().to_owned()),
            ))
        }
    });
    let mut rows: Vec<Element<'a, Message>> = vec![pages::setting_stacked(
        name,
        Some(
            tr("Applies to every “patina secret get” and “patina run”. The stricter level wins: a secret's own level counts where it is stricter. Entries of password managers always ask at least.")
                .to_owned(),
        ),
        control,
    )];
    if let Some(text) = &state.sources.level_refused {
        rows.push(notice(Severity::Warning, text.clone()));
    }
    let log = &state.sources.shown.log;
    let mut recent = column![
        ui::label(tr("Recent accesses"), look.font.body, c.text).font(crate::fonts::UI_MEDIUM)
    ]
    .spacing(look.space.s);
    if log.is_empty() {
        recent = recent.push(muted(tr("No script has asked yet.")));
    }
    for entry in log.iter().take(5) {
        recent = recent.push(
            column![
                ui::label(
                    format!("{} · {}", entry.decision, entry.names),
                    look.font.body,
                    c.text
                ),
                ui::label(
                    format!("{} · {}", entry.time, entry.program),
                    look.font.small,
                    c.muted
                ),
            ]
            .spacing(look.space.xxs),
        );
    }
    rows.push(recent.into());
    pages::card(Some(tr("Scripts")), None, rows)
}

fn locked_sources_hint<'a>() -> Element<'a, Message> {
    pages::card(
        Some(tr("Sources")),
        None,
        vec![muted(tr(
            "Unlock the vault to see and change the password managers.",
        ))],
    )
}

// ----- the page -----------------------------------------------------------------------------------

/// The parts of the page (the settings show each on a page of its own).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The sources, the entries table with its detail, the editor and the extras.
    Entries,
    /// The vault: no vault, unreadable, unlock, protection.
    Vault,
    /// The level for scripts and the recent accesses.
    Scripts,
}

/// "Entries & sources" (locked: the unlock card, so the page is of use on its own).
#[allow(
    dead_code,
    reason = "the settings pages that show the parts apart use them"
)]
pub fn entries_view<'a>(
    state: &'a State,
    v: &View<'a>,
    removing: &[String],
) -> Element<'a, Message> {
    parts(state, v, removing, &[Part::Entries])
}

/// "Vault": its state, the unlock card and the protection.
#[allow(
    dead_code,
    reason = "the settings pages that show the parts apart use them"
)]
pub fn vault_view<'a>(state: &'a State, v: &View<'a>, removing: &[String]) -> Element<'a, Message> {
    parts(state, v, removing, &[Part::Vault])
}

/// "Scripts & access".
#[allow(
    dead_code,
    reason = "the settings pages that show the parts apart use them"
)]
pub fn scripts_view<'a>(
    state: &'a State,
    v: &View<'a>,
    removing: &[String],
) -> Element<'a, Message> {
    parts(state, v, removing, &[Part::Scripts])
}

/// The whole page. `removing`: the ids of the KeePass files whose removal waits in the confirm
/// bar.
pub fn view<'a>(state: &'a State, v: &View<'a>, removing: &[String]) -> Element<'a, Message> {
    parts(
        state,
        v,
        removing,
        &[Part::Vault, Part::Entries, Part::Scripts],
    )
}

fn parts<'a>(
    state: &'a State,
    v: &View<'a>,
    removing: &[String],
    shown: &[Part],
) -> Element<'a, Message> {
    let look = ui::tokens();
    let has = |part: Part| shown.contains(&part);
    let mut top: Vec<Element<'a, Message>> = Vec::new();
    if has(Part::Vault) || has(Part::Entries) {
        if let Some(banner) = state.dialogs.banner(&state.shown) {
            top.push(banner);
        }
        if let Some(line) = result_line(&state.result) {
            top.push(line);
        }
    }
    let mut main: Vec<Element<'a, Message>> = Vec::new();
    let mut side: Vec<Element<'a, Message>> = Vec::new();
    match state.shown.phase {
        Phase::Unavailable => {
            if has(Part::Vault) || has(Part::Entries) {
                top.push(notice(
                    Severity::Error,
                    tr("Patina has no data folder here, so there can be no vault."),
                ))
            }
        }
        Phase::NoVault => {
            // A vault of 3.0 waits: the banner asks, and "Create a new vault instead" there is
            // the only way to a new one.
            if state.shown.legacy.is_none() && (has(Part::Vault) || has(Part::Entries)) {
                main.push(no_vault_card());
            }
        }
        Phase::Unreadable => {
            if let (Some(file), true) = (
                &state.shown.unreadable,
                has(Part::Vault) || has(Part::Entries),
            ) {
                top.push(unreadable_notice(file));
            }
        }
        Phase::Locked => {
            if has(Part::Vault) || has(Part::Entries) {
                main.push(unlock_card(state));
            }
            if has(Part::Entries) {
                side.push(locked_sources_hint());
            }
        }
        Phase::Unlocked => {
            if has(Part::Vault) {
                top.push(protection_card(state));
            }
            if has(Part::Entries) {
                if let Some(editor) = &state.editor {
                    top.push(editor_card(state, editor));
                }
                top.push(super::table::view::view(state, removing));
                main.extend(state.extras.cards(&state.shown));
            }
        }
    }
    if has(Part::Scripts) {
        side.push(scripts_card(state, v));
    }
    let mut page = column(top).spacing(look.space.l).width(Length::Fill);
    if pages::two_columns() && !main.is_empty() && !side.is_empty() {
        let gap = look.space.l;
        page = page.push(
            row![
                column(main).spacing(gap).width(Length::FillPortion(3)),
                column(side).spacing(gap).width(Length::FillPortion(2)),
            ]
            .spacing(gap)
            .align_y(Alignment::Start),
        );
    } else {
        page = page.extend(main).extend(side);
    }
    page.into()
}
