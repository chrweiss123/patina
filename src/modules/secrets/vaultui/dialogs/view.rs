// SPDX-License-Identifier: GPL-3.0-or-later
//! The frames and bodies of the dialogs (mockup 05 for "Create vault").

use iced::widget::{column, container, row, scrollable};
use iced::{Element, Length, Padding};

use super::widgets::{
    act, bar, code_grid, input, keys_text, labeled, level_cards, memory_text, point, progress,
    seconds_text, send, strength_bar, tick,
};
use super::{FactorPick, Field, Form, Level, Msg, Open, Step, Tick};
use crate::focus;
use crate::i18n::{fill, tr};
use crate::modules::secrets::settings::{Shown, Typed};
use crate::modules::secrets::vault2::{
    backup_folder_open_to_others, Cipher, FactorKind, KdfParams,
};
use crate::settings_ui::Message;
use crate::ui::{self, Hue, Kind, Notice, Segmented, Severity};

type El<'a> = Element<'a, Message>;

fn muted<'a>(text: impl Into<String>) -> El<'a> {
    let look = ui::tokens();
    ui::label(text, look.font.body, look.c.muted).into()
}

fn small<'a>(text: impl Into<String>) -> El<'a> {
    let look = ui::tokens();
    ui::label(text, look.font.small, look.c.muted).into()
}

fn heading<'a>(text: impl Into<String>) -> El<'a> {
    let look = ui::tokens();
    ui::label(text, look.font.body, look.c.text)
        .font(crate::fonts::UI_SEMIBOLD)
        .into()
}

fn notice<'a>(severity: Severity, text: impl Into<String>) -> El<'a> {
    Notice::new(severity, text).into()
}

/// A body that scrolls when the window is too low for it: `room` is the height of the window.
fn scroll<'a>(body: El<'a>, room: f32) -> El<'a> {
    let look = ui::tokens();
    // What the frame itself takes: the title, the buttons, the footnote and the padding.
    let chrome = crate::theme::dim::scaled(250.0);
    container(
        scrollable(container(body).padding(Padding {
            right: look.space.m,
            ..Padding::ZERO
        }))
        .width(Length::Fill),
    )
    .max_height((room - chrome).max(crate::theme::dim::scaled(160.0)))
    .into()
}

/// The dialog of the form: the frame of its step.
pub(super) fn dialog<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let Some(kind) = form.kind else {
        return column![].into();
    };
    match form.step() {
        Step::Form => form_step(kind, form, shown, room),
        Step::Code => code_step(kind, form, shown),
        Step::Verify => verify_step(form, shown),
        Step::Done => done_step(form, shown),
    }
}

fn title_of(kind: Open) -> &'static str {
    match kind {
        Open::Create => tr("Create vault"),
        Open::Params => tr("Change parameters"),
        Open::NewKey => tr("New cipher or new key"),
        Open::Password => tr("Change password"),
        Open::Factors => tr("Security keys and key files"),
        Open::Recovery => tr("New recovery code"),
        Open::Backup => tr("Backup"),
        Open::Restore => tr("Restore a backup"),
        Open::Migrate => tr("Take over the existing vault?"),
    }
}

fn mark_of(kind: Open) -> (ui::Name, Hue) {
    match kind {
        Open::Create | Open::Params | Open::NewKey => (ui::Name::Shield, Hue::Accent),
        Open::Password => (ui::Name::Lock, Hue::Accent),
        Open::Factors => (ui::Name::UsbKey, Hue::Accent),
        Open::Recovery => (ui::Name::Key, Hue::Warning),
        Open::Backup => (ui::Name::Download, Hue::Accent),
        Open::Restore => (ui::Name::History, Hue::Warning),
        Open::Migrate => (ui::Name::Shield, Hue::Info),
    }
}

fn frame<'a>(
    kind: Open,
    body: El<'a>,
    buttons: Vec<El<'a>>,
    footnote: Option<&str>,
    width: f32,
) -> El<'a> {
    let (name, hue) = mark_of(kind);
    let mut dialog = ui::Dialog::new(title_of(kind))
        .mark(name, hue)
        .body(body)
        .buttons(buttons)
        .max_width(width);
    if let Some(note) = footnote {
        dialog = dialog.footnote(note);
    }
    dialog.modal(None)
}

fn busy(form: &Form, shown: &Shown) -> bool {
    form.waiting || shown.job.working.is_some()
}

/// "Cancel" and the main button (off while the application works).
fn buttons<'a>(form: &Form, shown: &Shown, main: &str, kind: Kind) -> Vec<El<'a>> {
    let working = busy(form, shown);
    vec![
        act(
            tr("Cancel"),
            Kind::Secondary,
            (!working).then_some(Msg::Cancel),
        ),
        act(main, kind, (!working).then_some(Msg::Submit)),
    ]
}

fn error_of<'a>(form: &Form) -> Option<El<'a>> {
    form.error
        .as_ref()
        .map(|text| notice(Severity::Error, text.clone()))
}

/// What a running job says, in place of the buttons' hint.
fn working_part<'a>(form: &Form, shown: &Shown, what: &str) -> Option<El<'a>> {
    busy(form, shown).then(|| progress(shown, what))
}

fn submit_of(kind: Open) -> Msg {
    let _ = kind;
    Msg::Submit
}

fn form_step<'a>(kind: Open, form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    match kind {
        Open::Create => create(form, shown, room),
        Open::Params => params(form, shown, room),
        Open::NewKey => new_key(form, shown, room),
        Open::Password => password(form, shown),
        Open::Factors => factors(form, shown, room),
        Open::Recovery => recovery(form, shown),
        Open::Backup => backup(form, shown),
        Open::Restore => restore(form, shown, room),
        Open::Migrate => migrate(form, shown, room),
    }
}

// ----- the blocks shared by several dialogs --------------------------------------------------

pub fn cipher_name(cipher: Cipher) -> &'static str {
    match cipher {
        Cipher::XChaCha20Poly1305 => tr("XChaCha20-Poly1305"),
        Cipher::Aes256GcmSiv => tr("AES-256-GCM-SIV"),
        Cipher::Cascade => tr("Both (cascade)"),
    }
}

fn cipher_why(cipher: Cipher) -> &'static str {
    match cipher {
        Cipher::XChaCha20Poly1305 => tr("Default. Fast and safe on every device."),
        Cipher::Aes256GcmSiv => {
            tr("Uses the processor's AES hardware; safe against reused nonces.")
        }
        Cipher::Cascade => {
            tr("Both ciphers, one inside the other with their own keys: safe while either one is.")
        }
    }
}

fn cipher_choice<'a>(selected: Cipher) -> El<'a> {
    let options = Cipher::ALL
        .into_iter()
        .map(|cipher| (cipher, cipher_name(cipher).to_owned()))
        .collect();
    let choice = Segmented::new(options, selected, |cipher| send(Msg::Cipher(cipher)))
        .focus_group(focus::new_group());
    labeled(tr("Cipher"), choice.into(), Some(cipher_why(selected)))
}

fn level_block<'a>(form: &'a Form, shown: &'a Shown, submit: bool) -> El<'a> {
    let look = ui::tokens();
    let mut col = column![
        heading(tr("Protection level")),
        level_cards(form.level(), shown, &Level::ALL),
    ]
    .spacing(look.space.s);
    if form.level() == Level::Custom {
        let submit = submit.then_some(Msg::Submit);
        col = col.push(
            row![
                labeled(
                    tr("Memory (MiB)"),
                    input(
                        "vault-memory",
                        "1024",
                        &form.memory,
                        false,
                        Field::Memory,
                        submit.clone()
                    ),
                    None
                ),
                labeled(
                    tr("Passes"),
                    input(
                        "vault-passes",
                        "4",
                        &form.passes,
                        false,
                        Field::Passes,
                        submit.clone()
                    ),
                    None
                ),
                labeled(
                    tr("Threads"),
                    input(
                        "vault-threads",
                        "4",
                        &form.threads,
                        false,
                        Field::Threads,
                        submit
                    ),
                    None
                ),
            ]
            .spacing(look.space.m),
        );
        col = col.push(small(tr(
            "At least 64 MiB and 3 passes; at most 4 GiB, 16 passes and 8 threads.",
        )));
    }
    col.into()
}

fn password_pair<'a>(form: &'a Form, label: &str, submit: bool) -> El<'a> {
    let look = ui::tokens();
    let go = submit.then_some(Msg::Submit);
    column![
        labeled(
            label,
            input(
                "vault-password",
                tr("At least 8 characters"),
                &form.password,
                true,
                Field::Password,
                None
            ),
            None
        ),
        labeled(
            tr("Repeat the password"),
            input(
                "vault-repeat",
                tr("Type it once more"),
                &form.repeat,
                true,
                Field::Repeat,
                go
            ),
            None
        ),
        strength_bar(form.password.as_str()),
    ]
    .spacing(look.space.s)
    .into()
}

fn current_password<'a>(form: &'a Form) -> El<'a> {
    labeled(
        tr("Vault password"),
        input(
            "vault-current",
            tr("Your vault password"),
            &form.current,
            true,
            Field::Current,
            Some(Msg::Submit),
        ),
        None,
    )
}

/// The key file of the vault's key file lock, asked for when it has one: a change that gives
/// the vault a new key seals that lock again.
fn own_key_file<'a>(form: &'a Form, shown: &'a Shown) -> Option<El<'a>> {
    shown
        .info
        .factors
        .iter()
        .any(|chip| chip.kind == FactorKind::KeyFile)
        .then(|| {
            labeled(
                tr("Key file of the vault"),
                input(
                    "vault-own-keyfile",
                    "/home/…/vault.key",
                    &form.own_key_file,
                    false,
                    Field::OwnKeyFile,
                    Some(Msg::Submit),
                ),
                Some(tr("A new vault key seals its key file lock again.")),
            )
        })
}

/// How long one unlock of the vault takes now.
fn unlock_line(shown: &Shown) -> Option<String> {
    let kdf = shown.info.kdf?;
    let time = shown.info.unlock?;
    Some(fill(
        tr("Now: {settings}, one unlock takes {time}."),
        &[
            ("settings", &kdf_text(kdf)),
            ("time", seconds_text(time).trim_start_matches("≈ ")),
        ],
    ))
}

fn kdf_text(kdf: KdfParams) -> String {
    format!("{} · {}×", memory_text(kdf.mem_kib), kdf.passes)
}

// ----- Create vault ----------------------------------------------------------------------

fn create<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let secret_factor: El<'a> = match form.factor() {
        FactorPick::None => column![].into(),
        FactorPick::SecurityKey => column![
            labeled(
                tr("PIN of the key (if it has one)"),
                input("vault-pin", tr("PIN"), &form.pin, true, Field::Pin, None),
                None
            ),
            small(tr(
                "The key is registered when the vault is made: plug it in, and touch it when it blinks.",
            )),
            notice(
                Severity::Warning,
                tr(
                    "Register a second key as a spare afterwards. With one key only, losing it leaves the password and the recovery code as the only way in.",
                ),
            ),
        ]
        .spacing(look.space.s)
        .into(),
        FactorPick::KeyFile => labeled(
            tr("Key file (full path)"),
            input(
                "vault-keyfile",
                "/home/…/vault.key",
                &form.key_file,
                false,
                Field::KeyFile,
                None,
            ),
            Some(tr("Any file; keep it apart from the vault, and do not change it.")),
        ),
    };
    let factor = Segmented::new(
        vec![
            (FactorPick::None, tr("None").to_owned()),
            (
                FactorPick::SecurityKey,
                tr("Security key (FIDO2)").to_owned(),
            ),
            (FactorPick::KeyFile, tr("Key file").to_owned()),
        ],
        form.factor(),
        |pick| send(Msg::Factor(pick)),
    )
    .focus_group(focus::new_group());
    let mut left = column![
        level_block(form, shown, false),
        cipher_choice(form.cipher()),
        heading(tr("Password")),
        password_pair(form, tr("Vault password"), false),
        heading(tr("Second factor")),
        Element::from(factor),
        secret_factor,
        tick(
            tr("Create a recovery code (shown once, to write down)"),
            form.recovery,
            Tick::Recovery
        ),
        tick(
            tr("Write an encrypted backup every week"),
            form.weekly,
            Tick::Weekly
        ),
    ]
    .spacing(look.space.m);
    if form.weekly {
        left = left.push(labeled(
            tr("Backup folder (full path)"),
            input(
                "vault-backup-dir",
                "/home/…/backups",
                &form.dir,
                false,
                Field::Dir,
                None,
            ),
            None,
        ));
        if let Some(warning) = folder_warning(&form.dir) {
            left = left.push(warning);
        }
    }
    left = left.push(tick(
        tr("I understand: without the password, key or recovery code the vault stays closed for good."),
        form.understood,
        Tick::Understood,
    ));
    let mut body = column![row![
        container(left).width(Length::FillPortion(3)),
        container(summary(form, shown)).width(Length::FillPortion(2)),
    ]
    .spacing(look.space.xl)]
    .spacing(look.space.m);
    if let Some(work) = working_part(form, shown, tr("Creating the vault …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Create,
        scroll(body.into(), room),
        buttons(form, shown, tr("Create vault"), Kind::Primary),
        Some(tr(
            "Everything is encrypted on this computer; nothing leaves it.",
        )),
        980.0,
    )
}

/// "How your vault is protected": what the choices add up to, said honestly.
fn summary<'a>(form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let c = &look.c;
    let params = form.params().ok();
    let hardening = match params {
        Some(p) => {
            let time = match super::measured(shown, p) {
                Some(Some(time)) => format!(" · {}", seconds_text(time)),
                _ => String::new(),
            };
            format!("Argon2id · {}{time}", kdf_text(p))
        }
        None => tr("Argon2id · settings outside the allowed range").to_owned(),
    };
    let factor = match form.factor() {
        FactorPick::None => (
            tr("Password only").to_owned(),
            tr("Add a security key or key file for a second lock.").to_owned(),
        ),
        FactorPick::SecurityKey => (
            tr("Password and security key").to_owned(),
            tr("Both are needed to open the vault.").to_owned(),
        ),
        FactorPick::KeyFile => (
            tr("Password and key file").to_owned(),
            tr("Both are needed to open the vault.").to_owned(),
        ),
    };
    let recovery = if form.recovery {
        (
            tr("Recovery code").to_owned(),
            tr("56 characters in 14 groups; opens the vault if the password is lost.").to_owned(),
        )
    } else {
        (
            tr("No recovery code").to_owned(),
            tr("A lost password then cannot be recovered.").to_owned(),
        )
    };
    let backup = if form.weekly {
        (
            tr("Weekly encrypted backup").to_owned(),
            tr("Written to the folder you gave, in the vault's own encrypted format.").to_owned(),
        )
    } else {
        (
            tr("No automatic backup").to_owned(),
            tr("You can back up by hand at any time.").to_owned(),
        )
    };
    let items = column![
        point(
            cipher_name(form.cipher()).to_owned(),
            cipher_why(form.cipher()).to_owned()
        ),
        point(
            tr("Password hardening").to_owned(),
            hardening
        ),
        point(factor.0, factor.1),
        point(recovery.0, recovery.1),
        point(backup.0, backup.1),
        point(
            tr("Quantum-resistant symmetric encryption").to_owned(),
            tr("256-bit keys withstand quantum computers. The vault has no public-key part that one could break.")
                .to_owned()
        ),
    ]
    .spacing(look.space.m);
    container(
        column![
            ui::label(tr("How your vault is protected"), look.font.heading, c.text)
                .font(crate::fonts::UI_SEMIBOLD),
            items
        ]
        .spacing(look.space.l),
    )
    .padding(look.space.l)
    .width(Length::Fill)
    .style(ui::boxed(c.inset, c.border, 1.0, look.radius.l))
    .into()
}

// ----- the other dialogs ---------------------------------------------------------------------

fn params<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![muted(tr(
        "A harder key derivation makes every guess of the password slower. The password locks are sealed again; the entries stay as they are.",
    ))]
    .spacing(look.space.m);
    if let Some(line) = unlock_line(shown) {
        body = body.push(small(line));
    }
    body = body.push(level_block(form, shown, true));
    body = body.push(current_password(form));
    if let Some(own) = own_key_file(form, shown) {
        body = body.push(own);
    }
    let lowers = form
        .params()
        .ok()
        .is_some_and(|p| shown.info.kdf.is_some_and(|now| super::weaker(p, now)));
    if lowers {
        body = body.push(notice(
            Severity::Warning,
            tr("These settings are weaker than the vault has now. A thief who gets the file can then guess faster."),
        ));
        body = body.push(tick(
            tr("I lower the protection on purpose."),
            form.weaker,
            Tick::Weaker,
        ));
    }
    if let Some(work) = working_part(form, shown, tr("Sealing the password locks again …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Params,
        scroll(body.into(), room),
        buttons(form, shown, tr("Change parameters"), Kind::Primary),
        None,
        720.0,
    )
}

fn new_key<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![
        muted(tr(
            "The vault gets a new key, and every entry is sealed again with it. This takes longer the more entries there are; do not close Patina meanwhile.",
        )),
        cipher_choice(form.cipher()),
        current_password(form),
    ]
    .spacing(look.space.m);
    if let Some(own) = own_key_file(form, shown) {
        body = body.push(own);
    }
    if let Some(work) = working_part(form, shown, tr("Sealing every entry with the new key …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::NewKey,
        scroll(body.into(), room),
        buttons(form, shown, tr("Make a new key"), Kind::Primary),
        Some(tr(
            "The old file is replaced only when the new one is written and checked.",
        )),
        640.0,
    )
}

fn password<'a>(form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![
        labeled(
            tr("Current password"),
            input(
                "vault-current",
                tr("Your current password"),
                &form.current,
                true,
                Field::Current,
                None
            ),
            None
        ),
        password_pair(form, tr("New password"), true),
    ]
    .spacing(look.space.m);
    if let Some(own) = own_key_file(form, shown) {
        body = body.push(own);
    }
    if let Some(work) = working_part(form, shown, tr("Changing the password …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Password,
        body.into(),
        buttons(form, shown, tr("Change password"), Kind::Primary),
        Some(tr("The security keys stay valid. The vault gets a new key and, if it has a recovery code, a new one: write it down.")),
        560.0,
    )
}

fn factors<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let working = busy(form, shown);
    let mut body = column![muted(tr(
        "Security keys and key files are extra locks: the vault then opens only with the password and one of them.",
    )),
    muted(tr(
        "The first key or key file and a removed lock give the vault a new key and, if it has a recovery code, a new one (touch the key a second time when it blinks again).",
    ))]
    .spacing(look.space.m);
    body = body.push(current_password(form));
    if let Some(own) = own_key_file(form, shown) {
        body = body.push(own);
    }
    if let Some(text) = &form.done {
        body = body.push(notice(Severity::Success, text.clone()));
    }
    let keys = shown
        .info
        .factors
        .iter()
        .filter(|chip| chip.kind == FactorKind::Fido2HmacSecret)
        .count();
    let mut list = column![].spacing(look.space.s);
    if shown.info.factors.is_empty() {
        list = list.push(small(tr("No security key and no key file yet.")));
    }
    for chip in &shown.info.factors {
        let name = match chip.kind {
            FactorKind::Fido2HmacSecret => tr("Security key"),
            FactorKind::KeyFile => tr("Key file"),
        };
        let text = if chip.label.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {}", chip.label)
        };
        let sure = form.remove == Some(chip.id);
        let remove = act(
            if sure {
                tr("Really remove")
            } else {
                tr("Remove")
            },
            Kind::Danger,
            (!working).then_some(Msg::RemoveLock(chip.id)),
        );
        list = list.push(
            row![
                crate::present_view::text(text)
                    .size(look.font.body)
                    .color(look.c.text)
                    .width(Length::Fill),
                remove
            ]
            .spacing(look.space.m)
            .align_y(iced::Alignment::Center),
        );
    }
    body = body.push(list);
    if keys > 0 {
        body = body.push(small(keys_text(keys)));
    }
    if keys == 1 {
        body = body.push(notice(
            Severity::Warning,
            tr("Only one security key: add a spare and keep it in another place. A lost key cannot be replaced from the vault."),
        ));
    }
    body = body.push(heading(tr("Add a security key")));
    body = body.push(
        row![
            input(
                "vault-pin",
                tr("PIN (if the key has one)"),
                &form.pin,
                true,
                Field::Pin,
                None
            ),
            act(
                tr("Add key"),
                Kind::Primary,
                (!working).then_some(Msg::AddKey)
            ),
        ]
        .spacing(look.space.m)
        .align_y(iced::Alignment::Center),
    );
    body = body.push(heading(tr("Add a key file")));
    body = body.push(
        row![
            input(
                "vault-keyfile",
                "/home/…/vault.key",
                &form.key_file,
                false,
                Field::KeyFile,
                None
            ),
            act(
                tr("Add file"),
                Kind::Primary,
                (!working).then_some(Msg::AddKeyFile)
            ),
        ]
        .spacing(look.space.m)
        .align_y(iced::Alignment::Center),
    );
    if !shown.info.factors.is_empty() {
        body = body.push(tick(
            tr("Remove every key and key file: the vault then opens with the password alone."),
            form.confirm,
            Tick::Confirm,
        ));
        body = body.push(act(
            tr("Remove all"),
            Kind::Danger,
            (!working).then_some(Msg::RemoveFactors),
        ));
    }
    if let Some(work) = working_part(form, shown, tr("Changing the locks …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Factors,
        scroll(body.into(), room),
        vec![act(
            tr("Close"),
            Kind::Secondary,
            (!working).then_some(Msg::Cancel),
        )],
        Some(tr("Touch the key when it blinks.")),
        640.0,
    )
}

fn recovery<'a>(form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![
        muted(tr(
            "A new recovery code opens the vault if the password is lost. It is shown once; write it down.",
        )),
        muted(tr(
            "The vault gets a new key with it, so a copy of the vault from before no longer gives a key that opens it.",
        )),
        current_password(form),
    ]
    .spacing(look.space.m);
    if let Some(own) = own_key_file(form, shown) {
        body = body.push(own);
    }
    body = body.push(tick(
        tr("I know that the old code stops working."),
        form.confirm,
        Tick::Confirm,
    ));
    if let Some(work) = working_part(form, shown, tr("Making the code …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Recovery,
        body.into(),
        buttons(form, shown, tr("Make a new code"), Kind::Primary),
        None,
        560.0,
    )
}

/// A warning when other users can change the backup folder typed in.
fn folder_warning<'a>(dir: &Typed) -> Option<El<'a>> {
    let dir = std::path::Path::new(dir.as_str());
    (dir.is_absolute() && backup_folder_open_to_others(dir)).then(|| {
        notice(
            Severity::Warning,
            tr("Other users can change this folder: they could delete your backups or put older ones in their place. Choose a folder only you can write to."),
        )
    })
}

fn backup<'a>(form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let working = busy(form, shown);
    let mut body = column![
        muted(tr(
            "A backup is the vault file in its own encrypted format: it opens with the same password, and only with it.",
        )),
        labeled(
            tr("Backup folder (full path)"),
            input(
                "vault-backup-dir",
                "/home/…/backups",
                &form.dir,
                false,
                Field::Dir,
                Some(Msg::Submit)
            ),
            None
        ),
        tick(
            tr("Write an encrypted backup every week"),
            form.weekly,
            Tick::Weekly
        ),
    ]
    .spacing(look.space.m);
    if let Some(warning) = folder_warning(&form.dir) {
        body = body.push(warning);
    }
    if let Some(work) = working_part(form, shown, tr("Writing the backup …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    let mut buttons = vec![act(
        tr("Restore a backup instead"),
        Kind::Ghost,
        (!working).then_some(Msg::ToRestore),
    )];
    buttons.extend(self::buttons(form, shown, tr("Back up now"), Kind::Primary));
    frame(
        Open::Backup,
        body.into(),
        buttons,
        Some(tr("Keep backups on another disk or computer.")),
        640.0,
    )
}

fn restore<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![
        notice(
            Severity::Warning,
            tr("The backup replaces the vault of this computer. The vault is checked first; the old file is kept as a copy."),
        ),
        labeled(
            tr("Backup file (full path)"),
            input(
                "vault-restore-file",
                "/home/…/patina-vault.pvault",
                &form.file,
                false,
                Field::File,
                None
            ),
            None
        ),
    ]
    .spacing(look.space.m);
    body = body.push(if form.use_code {
        labeled(
            tr("Recovery code"),
            input(
                "vault-code",
                "XXXX-XXXX-…",
                &form.code,
                true,
                Field::Code,
                None,
            ),
            None,
        )
    } else {
        labeled(
            tr("Vault password of the backup"),
            input(
                "vault-password",
                tr("Password"),
                &form.password,
                true,
                Field::Password,
                None,
            ),
            None,
        )
    });
    body = body.push(tick(
        tr("Open the backup with the recovery code"),
        form.use_code,
        Tick::UseCode,
    ));
    body = body.push(labeled(
        tr("Key file (if the backup has one)"),
        input(
            "vault-keyfile",
            "/home/…/vault.key",
            &form.key_file,
            false,
            Field::KeyFile,
            None,
        ),
        None,
    ));
    body = body.push(tick(
        tr("Accept protection weaker than the vault had."),
        form.weaker,
        Tick::Weaker,
    ));
    body = body.push(tick(
        tr("I know that the backup replaces the vault."),
        form.confirm,
        Tick::Confirm,
    ));
    if let Some(work) = working_part(form, shown, tr("Checking and restoring the backup …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        Open::Restore,
        scroll(body.into(), room),
        buttons(form, shown, tr("Restore"), Kind::Danger),
        None,
        640.0,
    )
}

fn migrate<'a>(form: &'a Form, shown: &'a Shown, room: f32) -> El<'a> {
    let look = ui::tokens();
    let mut body = column![muted(tr(
        "Patina found the vault of the earlier version. It can be taken over into the new format with stronger protection.",
    ))]
    .spacing(look.space.m);
    if let Some(old) = shown.legacy {
        body = body.push(small(fill(
            tr("The old vault: {size} KiB, key derivation {settings}."),
            &[
                ("size", &(old.size / 1024 + 1).to_string()),
                (
                    "settings",
                    &kdf_text(KdfParams {
                        mem_kib: old.memory_kib,
                        passes: old.passes,
                        lanes: 1,
                    }),
                ),
            ],
        )));
        if old.security_key {
            body = body.push(notice(
                Severity::Info,
                tr("The old vault needs its security key: plug it in and touch it when it blinks (twice). The new vault needs the same key too."),
            ));
        }
    }
    body = body.push(
        column![
            point(
                tr("A copy first").to_owned(),
                tr("The old file is copied next to itself before anything else happens.")
                    .to_owned()
            ),
            point(
                tr("Your password stays").to_owned(),
                tr("The new vault opens with the same password; its entries are the same.")
                    .to_owned()
            ),
            point(
                tr("A recovery code").to_owned(),
                tr("You get one to write down, shown once.").to_owned()
            ),
            point(
                tr("Declining changes nothing").to_owned(),
                tr("The old file is not touched; you can take it over later.").to_owned()
            ),
        ]
        .spacing(look.space.m),
    );
    body = body.push(labeled(
        tr("Password of the old vault"),
        input(
            "vault-password",
            tr("Password"),
            &form.password,
            true,
            Field::Password,
            Some(Msg::Submit),
        ),
        None,
    ));
    if let Some(work) = working_part(form, shown, tr("Taking over the vault …")) {
        body = body.push(work);
    }
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    let working = busy(form, shown);
    frame(
        Open::Migrate,
        scroll(body.into(), room),
        vec![
            act(
                tr("Not now"),
                Kind::Secondary,
                (!working).then_some(Msg::Cancel),
            ),
            act(
                tr("Take over"),
                Kind::Primary,
                (!working).then_some(submit_of(Open::Migrate)),
            ),
        ],
        None,
        640.0,
    )
}

// ----- the steps after the form --------------------------------------------------------------

/// The recovery code, shown once.
fn code_step<'a>(kind: Open, form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let code = shown
        .job
        .recovery_code
        .as_ref()
        .map(Typed::as_str)
        .unwrap_or_default();
    let mut body = column![
        notice(
            Severity::Warning,
            tr("This is the only time the code is shown. Write it down and keep it apart from the vault and the password."),
        ),
        code_grid(code),
        act(tr("Copy"), Kind::Secondary, Some(Msg::CopyCode)),
        tick(
            tr("I stored the code in a safe place."),
            form.stored,
            Tick::Stored
        ),
    ]
    .spacing(look.space.m);
    if let Some(text) = &form.done {
        body = body.push(small(text.clone()));
    }
    if let Some(note) = copy_note(kind, shown) {
        body = body.push(note);
    }
    frame(
        kind,
        body.into(),
        vec![
            act(tr("Close"), Kind::Secondary, Some(Msg::Cancel)),
            act(
                tr("Next: check the code"),
                Kind::Primary,
                form.stored.then_some(Msg::Submit),
            ),
        ],
        Some(tr(
            "The clipboard is cleared after a short time. Paper is safest.",
        )),
        720.0,
    )
}

/// Two groups of the code typed back.
fn verify_step<'a>(form: &'a Form, _shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let kind = form.kind.unwrap_or(Open::Create);
    let named = |at: usize| {
        fill(
            tr("Group {number} of the code"),
            &[("number", &(at + 1).to_string())],
        )
    };
    let mut body = column![
        muted(tr("Type two groups of the code to show that you have it.")),
        labeled(
            &named(form.verify[0]),
            input(
                "vault-group-a",
                "XXXX",
                &form.group_a,
                true,
                Field::GroupA,
                None
            ),
            None
        ),
        labeled(
            &named(form.verify[1]),
            input(
                "vault-group-b",
                "XXXX",
                &form.group_b,
                true,
                Field::GroupB,
                Some(Msg::Submit)
            ),
            None
        ),
    ]
    .spacing(look.space.m);
    if let Some(error) = error_of(form) {
        body = body.push(error);
    }
    frame(
        kind,
        body.into(),
        vec![
            act(tr("Close"), Kind::Secondary, Some(Msg::Cancel)),
            act(tr("Check"), Kind::Primary, Some(Msg::Submit)),
        ],
        Some(tr("Closing now wipes the code; the vault stays as it is.")),
        560.0,
    )
}

fn done_step<'a>(form: &'a Form, shown: &'a Shown) -> El<'a> {
    let look = ui::tokens();
    let kind = form.kind.unwrap_or(Open::Create);
    let text = form.done.clone().unwrap_or_else(|| tr("Done.").to_owned());
    let mut body = column![
        notice(Severity::Success, text),
        bar(1.0, look.c.success.solid),
    ]
    .spacing(look.space.m);
    if let Some(note) = copy_note(kind, shown) {
        body = body.push(note);
    }
    frame(
        kind,
        body.into(),
        vec![act(tr("Close"), Kind::Primary, Some(Msg::Submit))],
        None,
        520.0,
    )
}

/// After a take-over: where the copy of the old vault lies.
fn copy_note<'a>(kind: Open, shown: &Shown) -> Option<El<'a>> {
    let path = shown
        .import_backup
        .as_ref()
        .filter(|_| kind == Open::Migrate)?;
    Some(small(fill(
        tr("The copy of the old vault: {path}"),
        &[("path", path)],
    )))
}

// ----- the banner of the page --------------------------------------------------------------

/// While a vault of 3.0 waits to be taken over: a notice with the way to do it.
pub(super) fn banner<'a>(shown: &'a Shown) -> Option<El<'a>> {
    shown.legacy?;
    let look = ui::tokens();
    let actions = row![
        act(
            tr("Take over …"),
            Kind::Primary,
            Some(Msg::Open(Open::Migrate))
        ),
        act(
            tr("Create a new vault instead"),
            Kind::Secondary,
            Some(Msg::Open(Open::Create))
        ),
    ]
    .spacing(look.space.m);
    Some(
        Notice::new(
            Severity::Info,
            tr("The vault of the earlier version is not taken over yet. It stays untouched until you do."),
        )
        .title(tr("Take over the existing vault?"))
        .action(actions)
        .into(),
    )
}
