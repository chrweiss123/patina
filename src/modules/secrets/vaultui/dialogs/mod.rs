// SPDX-License-Identifier: GPL-3.0-or-later
//! The dialogs of the vault: a modal layer over the settings dialog. While one is open its
//! controls are the only stops of the keyboard focus (`focus::disable_before`), Escape cancels.
//!
//! One [`Form`] serves every dialog ([`Open`] says which): the protection level cards, the cipher,
//! the passwords, the second factor and the like are the same blocks in different bodies.
//!
//! * `Create`: "Create vault" (mockup 05), then the recovery code, shown once, and its check.
//! * `Params`: new key derivation settings (the password locks are sealed again).
//! * `NewKey`: a new vault key, optionally another cipher (every entry is sealed again, with
//!   progress), `Password`, `Factors` (add a security key or key file, remove one),
//!   `Recovery` (a new code).
//! * `Backup` and `Restore`, `Migrate` (the vault of 3.0).
//!
//! The form holds what the user typed in [`Typed`] buffers (wiped on drop, never printed). The
//! application takes it out when it acts (`take_*`); the dialog learns the outcome from
//! [`State::sync`] (the application's [`Shown`]), so it needs no message for it.

use std::path::PathBuf;
use std::time::Duration;

use iced::Element;

use crate::i18n::tr;
use crate::modules::secrets::session::ops::{CreateSpec, FactorChoice, Op};
use crate::modules::secrets::settings::{Shown, Typed};
use crate::modules::secrets::tools::generator::typed_estimate_bits;
use crate::modules::secrets::vault::{Password, MIN_PASSWORD_CHARS};
use crate::modules::secrets::vault2::{Cipher, Id, KdfParams, Policy, RecoveryCode};
use crate::settings_ui::Message;

#[cfg(not(fuzzing))]
pub mod app;
pub mod de;
mod view;
pub use view::cipher_name;
pub use widgets::{memory_text, seconds_text};
mod widgets;

#[cfg(test)]
mod tests;

/// Which dialog to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Open {
    /// "Create vault" (mockup 05).
    Create,
    /// New key derivation settings ("Change parameters").
    Params,
    /// A new vault key and cipher.
    NewKey,
    Password,
    /// Add or remove security keys and key files.
    Factors,
    /// A new recovery code.
    Recovery,
    Backup,
    Restore,
    /// "Take over the vault of the earlier version?"
    Migrate,
}

/// The protection level cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Standard,
    High,
    Maximum,
    Custom,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Standard, Level::High, Level::Maximum, Level::Custom];

    /// The key derivation of a ready-made level (`None`: custom).
    pub fn params(self) -> Option<KdfParams> {
        #[cfg(test)]
        {
            // Tests use the smallest settings the test environment takes.
            let (mem_kib, passes) = match self {
                Level::Standard => (64, 1),
                Level::High => (1024, 2),
                Level::Maximum => (2048, 3),
                Level::Custom => return None,
            };
            Some(KdfParams {
                mem_kib,
                passes,
                lanes: 1,
            })
        }
        #[cfg(not(test))]
        {
            use crate::modules::secrets::vault2::Preset;
            let preset = match self {
                Level::Standard => Preset::Standard,
                Level::High => Preset::High,
                Level::Maximum => Preset::Maximum,
                Level::Custom => return None,
            };
            Some(preset.params(crate::modules::secrets::vault2::lanes_here()))
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Level::Standard => tr("Standard"),
            Level::High => tr("High"),
            Level::Maximum => tr("Maximum"),
            Level::Custom => tr("Custom"),
        }
    }

    /// Which ready-made level `params` is (the vault's own).
    pub fn of(params: KdfParams) -> Level {
        Level::ALL
            .into_iter()
            .find(|level| {
                level
                    .params()
                    .is_some_and(|p| p.mem_kib == params.mem_kib && p.passes == params.passes)
            })
            .unwrap_or(Level::Custom)
    }
}

/// The limits the key derivation settings must stay within.
pub fn policy() -> Policy {
    #[cfg(test)]
    return Policy {
        floor: KdfParams {
            mem_kib: 64,
            passes: 1,
            lanes: 1,
        },
        ceiling: KdfParams {
            mem_kib: 4096,
            passes: 4,
            lanes: 4,
        },
    };
    #[cfg(not(test))]
    return Policy::CURRENT;
}

/// The second factor of a new vault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactorPick {
    None,
    SecurityKey,
    KeyFile,
}

/// The text fields of the dialogs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Password,
    Repeat,
    /// The PIN of a security key.
    Pin,
    KeyFile,
    /// The key file of a key file lock the vault has (a change that seals every lock again
    /// needs it).
    OwnKeyFile,
    /// A folder (backup).
    Dir,
    /// A file (a backup to restore).
    File,
    /// A recovery code typed to open a backup.
    Code,
    Memory,
    Passes,
    Threads,
    /// The vault password asked for before a change.
    Current,
    /// The first and the second group of the recovery code asked for.
    GroupA,
    GroupB,
}

/// The ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// "I understand that without password, key or recovery code the vault stays closed."
    Understood,
    /// A recovery code is made.
    Recovery,
    /// A backup every week.
    Weekly,
    /// "I stored the code."
    Stored,
    /// The protection is lowered on purpose.
    Weaker,
    /// The restore replaces what is there / the old code stops working.
    Confirm,
    /// A restore opens with a recovery code, not the password.
    UseCode,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Open(Open),
    /// Escape or "Cancel".
    Cancel,
    Input(Field, Typed),
    Level(Level),
    Cipher(Cipher),
    Factor(FactorPick),
    Tick(Tick, bool),
    /// The main button of the step.
    Submit,
    CopyCode,
    /// "Remove" next to a security key or key file; the second press does it.
    RemoveLock(Id),
    /// "Add a security key" and "Add a key file" in the factor dialog.
    AddKey,
    AddKeyFile,
    /// "Remove every factor": the plain password remains.
    RemoveFactors,
    /// "Restore a backup instead" in the backup dialog.
    ToRestore,
}

/// What a dialog wants done by the application. Secrets are not in here: the application takes
/// them out of the form (`take_*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Measure the unlock time of the levels (and the vault's own).
    Measure,
    Create,
    /// The operations of [`State::take_job`].
    Job,
    Restore,
    Import,
    /// The recovery code was written down (or the user gave up): it is wiped.
    CodeSeen,
    CopyCode,
}

/// The steps of a dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Form,
    /// The recovery code, shown once.
    Code,
    /// Two groups of it typed back.
    Verify,
    Done,
}

/// What a button of the factor dialog does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactorJob {
    AddKey,
    AddKeyFile,
    Remove(Id),
    RemoveAll,
}

#[derive(Default)]
pub struct Form {
    pub kind: Option<Open>,
    pub step: Option<Step>,
    pub level: Option<Level>,
    pub cipher: Option<Cipher>,
    pub factor: Option<FactorPick>,
    pub password: Typed,
    pub repeat: Typed,
    pub pin: Typed,
    pub key_file: Typed,
    pub own_key_file: Typed,
    pub dir: Typed,
    pub file: Typed,
    pub code: Typed,
    pub memory: Typed,
    pub passes: Typed,
    pub threads: Typed,
    pub current: Typed,
    pub group_a: Typed,
    pub group_b: Typed,
    pub understood: bool,
    pub recovery: bool,
    pub weekly: bool,
    pub stored: bool,
    pub weaker: bool,
    pub confirm: bool,
    pub use_code: bool,
    /// The groups (0 to 13) the check asks for.
    pub verify: [usize; 2],
    /// A step was handed to the application and its outcome is awaited.
    pub waiting: bool,
    pub error: Option<String>,
    /// What the dialog says when it is done.
    pub done: Option<String>,
    /// The lock whose "Remove" was pressed once.
    pub remove: Option<Id>,
    factor_job: Option<FactorJob>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Form")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
pub struct State {
    form: Form,
}

/// What the key derivation fields say.
pub fn custom_params(form: &Form) -> Result<KdfParams, &'static str> {
    let number = |typed: &Typed| typed.as_str().trim().parse::<u32>().ok();
    let (Some(mib), Some(passes), Some(threads)) = (
        number(&form.memory),
        number(&form.passes),
        number(&form.threads),
    ) else {
        return Err(tr("Memory, passes and threads are whole numbers."));
    };
    let params = KdfParams {
        mem_kib: mib.saturating_mul(1024),
        passes,
        lanes: threads,
    };
    if policy().acceptable(params) {
        Ok(params)
    } else {
        Err(tr(
            "Outside the allowed range: at least 64 MiB and 3 passes, at most 4 GiB, 16 passes and 8 threads.",
        ))
    }
}

/// The estimate of a password as a share of the bar (0 to 1) and in words.
pub fn strength(password: &str) -> Option<(f32, &'static str)> {
    if password.is_empty() {
        return None;
    }
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Some((0.1, tr("Too short: at least 8 characters.")));
    }
    let bits = typed_estimate_bits(password) as f32;
    let words = if bits < 45.0 {
        tr("Weak: a longer password or a passphrase of several words is better.")
    } else if bits < 70.0 {
        tr("Fair: a few more characters make it strong.")
    } else if bits < 100.0 {
        tr("Strong")
    } else {
        tr("Strong · long passphrase")
    };
    Some(((bits / 110.0).clamp(0.05, 1.0), words))
}

impl Form {
    fn new(kind: Open, shown: &Shown) -> Form {
        let mut form = Form {
            kind: Some(kind),
            step: Some(Step::Form),
            level: Some(Level::High),
            cipher: Some(Cipher::XChaCha20Poly1305),
            factor: Some(FactorPick::None),
            recovery: true,
            ..Form::default()
        };
        if matches!(kind, Open::Create | Open::Backup) {
            form.dir = Typed::new(shown.backup_dir.clone());
            form.weekly = shown.backup_weekly;
        }
        if kind == Open::Params {
            // The vault's own level to start from.
            if let Some(kdf) = shown.info.kdf {
                form.level = Some(Level::of(kdf));
                form.memory = Typed::new((kdf.mem_kib / 1024).max(1).to_string());
                form.passes = Typed::new(kdf.passes.to_string());
                form.threads = Typed::new(kdf.lanes.to_string());
            }
        }
        if kind == Open::NewKey {
            form.cipher = shown.info.cipher.or(form.cipher);
        }
        if form.memory.is_empty() {
            if let Some(high) = Level::High.params() {
                form.memory = Typed::new((high.mem_kib / 1024).max(1).to_string());
                form.passes = Typed::new(high.passes.to_string());
                form.threads = Typed::new(high.lanes.to_string());
            }
        }
        form
    }

    pub fn step(&self) -> Step {
        self.step.unwrap_or(Step::Form)
    }

    pub fn level(&self) -> Level {
        self.level.unwrap_or(Level::High)
    }

    pub fn cipher(&self) -> Cipher {
        self.cipher.unwrap_or(Cipher::XChaCha20Poly1305)
    }

    pub fn factor(&self) -> FactorPick {
        self.factor.unwrap_or(FactorPick::None)
    }

    /// The key derivation settings the cards and fields say.
    pub fn params(&self) -> Result<KdfParams, &'static str> {
        match self.level().params() {
            Some(params) => Ok(params),
            None => custom_params(self),
        }
    }

    fn slot(&mut self, field: Field) -> &mut Typed {
        match field {
            Field::Password => &mut self.password,
            Field::Repeat => &mut self.repeat,
            Field::Pin => &mut self.pin,
            Field::KeyFile => &mut self.key_file,
            Field::OwnKeyFile => &mut self.own_key_file,
            Field::Dir => &mut self.dir,
            Field::File => &mut self.file,
            Field::Code => &mut self.code,
            Field::Memory => &mut self.memory,
            Field::Passes => &mut self.passes,
            Field::Threads => &mut self.threads,
            Field::Current => &mut self.current,
            Field::GroupA => &mut self.group_a,
            Field::GroupB => &mut self.group_b,
        }
    }

    /// Why the main button cannot go yet (`None`: it can).
    pub fn problem(&self, shown: &Shown) -> Option<&'static str> {
        let kind = self.kind?;
        let short = |typed: &Typed| typed.as_str().chars().count() < MIN_PASSWORD_CHARS;
        match kind {
            Open::Create => {
                if short(&self.password) {
                    return Some(tr("The vault password needs at least 8 characters."));
                }
                if self.password != self.repeat {
                    return Some(tr("The two passwords differ."));
                }
                if let Err(problem) = self.params() {
                    return Some(problem);
                }
                if self.factor() == FactorPick::KeyFile
                    && !self.key_file.as_str().trim().starts_with('/')
                {
                    return Some(tr("Give the full path of the key file."));
                }
                if self.weekly && !self.dir.as_str().trim().starts_with('/') {
                    return Some(tr("Give the full path of the backup folder."));
                }
                (!self.understood).then_some(tr(
                    "Tick that without password, key or recovery code the vault stays closed.",
                ))
            }
            Open::Migrate => self
                .password
                .is_empty()
                .then_some(tr("Type the password of the old vault.")),
            Open::Params => {
                if self.current.is_empty() {
                    return Some(tr("Type the vault password."));
                }
                let params = match self.params() {
                    Ok(params) => params,
                    Err(problem) => return Some(problem),
                };
                (shown.info.kdf.is_some_and(|now| weaker(params, now)) && !self.weaker)
                    .then_some(tr("Tick that you lower the protection on purpose."))
            }
            Open::NewKey => self
                .current
                .is_empty()
                .then_some(tr("Type the vault password.")),
            Open::Password => {
                if self.current.is_empty() {
                    return Some(tr("Type the current password."));
                }
                if short(&self.password) {
                    return Some(tr("The vault password needs at least 8 characters."));
                }
                (self.password != self.repeat).then_some(tr("The two passwords differ."))
            }
            Open::Factors => None,
            Open::Recovery => {
                if self.current.is_empty() {
                    return Some(tr("Type the vault password."));
                }
                (!self.confirm).then_some(tr("Tick that the old code stops working."))
            }
            Open::Backup => (!self.dir.as_str().trim().starts_with('/'))
                .then_some(tr("Give the full path of the backup folder.")),
            Open::Restore => {
                if !self.file.as_str().trim().starts_with('/') {
                    return Some(tr("Give the full path of the backup file."));
                }
                if self.use_code {
                    if self.code.is_empty() {
                        return Some(tr("Type the recovery code."));
                    }
                } else if self.password.is_empty() {
                    return Some(tr("Type the vault password of the backup."));
                }
                (!self.confirm).then_some(tr("Tick that the backup replaces the vault."))
            }
        }
    }

    /// Wipes what was typed (the buffers wipe themselves when they are replaced).
    fn wipe(&mut self) {
        *self = Form::default();
    }
}

/// Whether `new` is weaker than `old` in memory or passes.
pub fn weaker(new: KdfParams, old: KdfParams) -> bool {
    new.mem_kib < old.mem_kib || new.passes < old.passes
}

impl State {
    pub fn is_open(&self) -> bool {
        self.form.kind.is_some()
    }

    pub fn update(&mut self, msg: Msg, shown: &Shown) -> Option<Request> {
        if let Msg::Open(kind) = msg {
            self.form = Form::new(kind, shown);
            return self.wants_measure(shown).then_some(Request::Measure);
        }
        let kind = self.form.kind?;
        if self.form.waiting || shown.job.working.is_some() {
            // The application works: nothing changes under it.
            return None;
        }
        let form = &mut self.form;
        match msg {
            Msg::Open(_) => {}
            Msg::Cancel => {
                // The recovery code is wiped with the dialog.
                let had_code = matches!(form.step(), Step::Code | Step::Verify);
                form.wipe();
                return had_code.then_some(Request::CodeSeen);
            }
            Msg::Input(field, typed) => {
                form.error = None;
                *form.slot(field) = typed;
            }
            Msg::Level(level) => {
                form.level = Some(level);
                if let Some(p) = level.params() {
                    form.memory = Typed::new((p.mem_kib / 1024).max(1).to_string());
                    form.passes = Typed::new(p.passes.to_string());
                    form.threads = Typed::new(p.lanes.to_string());
                }
            }
            Msg::Cipher(cipher) => form.cipher = Some(cipher),
            Msg::Factor(pick) => form.factor = Some(pick),
            Msg::Tick(tick, on) => match tick {
                Tick::Understood => form.understood = on,
                Tick::Recovery => form.recovery = on,
                Tick::Weekly => form.weekly = on,
                Tick::Stored => form.stored = on,
                Tick::Weaker => form.weaker = on,
                Tick::Confirm => form.confirm = on,
                Tick::UseCode => form.use_code = on,
            },
            Msg::CopyCode => return Some(Request::CopyCode),
            Msg::Submit => return self.submit(kind, shown),
            Msg::RemoveLock(_) | Msg::AddKey | Msg::AddKeyFile | Msg::RemoveFactors
                if form.current.is_empty() =>
            {
                form.error = Some(tr("Type the vault password.").to_owned());
            }
            Msg::RemoveLock(id) => {
                if form.remove != Some(id) {
                    form.remove = Some(id);
                    return None;
                }
                return Self::start(form, FactorJob::Remove(id));
            }
            Msg::AddKey => return Self::start(form, FactorJob::AddKey),
            Msg::AddKeyFile => {
                if !form.key_file.as_str().trim().starts_with('/') {
                    form.error = Some(tr("Give the full path of the key file.").to_owned());
                    return None;
                }
                return Self::start(form, FactorJob::AddKeyFile);
            }
            Msg::RemoveFactors => {
                if !form.confirm {
                    form.error = Some(
                        tr("Tick the box first: the vault then opens with the password alone.")
                            .to_owned(),
                    );
                    return None;
                }
                return Self::start(form, FactorJob::RemoveAll);
            }
            Msg::ToRestore => *form = Form::new(Open::Restore, shown),
        }
        None
    }

    /// A button of the factor dialog: the job waits for the application.
    fn start(form: &mut Form, job: FactorJob) -> Option<Request> {
        form.remove = None;
        form.factor_job = Some(job);
        form.waiting = true;
        form.error = None;
        form.done = None;
        Some(Request::Job)
    }

    fn submit(&mut self, kind: Open, shown: &Shown) -> Option<Request> {
        let form = &mut self.form;
        match form.step() {
            Step::Done => {
                form.wipe();
                return None;
            }
            Step::Code => {
                if form.stored {
                    form.step = Some(Step::Verify);
                }
                return None;
            }
            Step::Verify => return self.check_groups(shown),
            Step::Form => {}
        }
        if let Some(problem) = form.problem(shown) {
            form.error = Some(problem.to_owned());
            return None;
        }
        form.error = None;
        form.waiting = true;
        Some(match kind {
            Open::Create => Request::Create,
            Open::Migrate => Request::Import,
            Open::Restore => Request::Restore,
            _ => Request::Job,
        })
    }

    /// The check of two groups of the recovery code: right, and the code is wiped.
    fn check_groups(&mut self, shown: &Shown) -> Option<Request> {
        let form = &mut self.form;
        let Some(code) = shown.job.recovery_code.as_ref() else {
            form.step = Some(Step::Done);
            return None;
        };
        let groups: Vec<&str> = code.as_str().split('-').collect();
        let same = |typed: &Typed, at: usize| {
            groups
                .get(at)
                .is_some_and(|group| typed.as_str().trim().eq_ignore_ascii_case(group))
        };
        if same(&form.group_a, form.verify[0]) && same(&form.group_b, form.verify[1]) {
            form.group_a.clear();
            form.group_b.clear();
            form.stored = false;
            form.step = Some(Step::Done);
            form.error = None;
            return Some(Request::CodeSeen);
        }
        form.error = Some(tr("These groups do not match the code. Look at it again.").to_owned());
        None
    }

    /// Whether the cards of the levels lack a time to show for a ready-made level.
    fn wants_measure(&self, shown: &Shown) -> bool {
        matches!(
            self.form.kind,
            Some(Open::Create | Open::Params | Open::Migrate)
        ) && Level::ALL
            .iter()
            .filter_map(|level| level.params())
            .any(|p| measured(shown, p).is_none())
    }

    /// The vault locked: what was typed for a change of the open vault goes.
    pub fn locked(&mut self) {
        // Create, restore and migrate start from a locked vault.
        if !matches!(
            self.form.kind,
            Some(Open::Restore | Open::Migrate | Open::Create)
        ) {
            self.form.wipe();
        }
    }

    /// The outcome of what the form handed over, from the application's data (see the module
    /// docs).
    pub fn sync(&mut self, shown: &Shown) {
        let form = &mut self.form;
        if !form.waiting || shown.job.working.is_some() {
            return;
        }
        let Some((text, error)) = shown.job.result.clone() else {
            return;
        };
        form.waiting = false;
        form.remove = None;
        if error {
            form.error = Some(text);
            return;
        }
        form.password.clear();
        form.repeat.clear();
        form.current.clear();
        form.pin.clear();
        form.code.clear();
        if shown.job.recovery_code.is_some() {
            form.step = Some(Step::Code);
            form.stored = false;
            form.verify = pick_groups();
        } else if form.kind != Some(Open::Factors) {
            form.step = Some(Step::Done);
        }
        // The factor dialog stays: one change after the other, each with its result line.
        form.done = Some(text);
    }

    // ----- what the application takes out ------------------------------------------------

    /// For [`Request::Create`]: what the new vault is made of, and the backup folder to
    /// keep (a weekly backup was ticked).
    pub fn take_create(&mut self) -> Option<(CreateSpec, Option<String>)> {
        let form = &mut self.form;
        let params = form.params().ok()?;
        let factor = match form.factor() {
            FactorPick::None => FactorChoice::None,
            FactorPick::SecurityKey => FactorChoice::SecurityKey {
                pin: (!form.pin.is_empty()).then(|| Password::new(form.pin.as_str().as_bytes())),
            },
            FactorPick::KeyFile => {
                FactorChoice::KeyFile(PathBuf::from(form.key_file.as_str().trim()))
            }
        };
        let spec = CreateSpec {
            password: Password::new(form.password.as_str().as_bytes()),
            cipher: form.cipher(),
            params,
            factor,
            recovery: form.recovery,
            label: String::new(),
        };
        let dir = form.dir.as_str().trim().to_owned();
        let backup = (dir.starts_with('/') && form.weekly).then_some(dir);
        Some((spec, backup))
    }

    /// For [`Request::Import`]: the password of the old vault and what the new one is made of
    /// (High, XChaCha20-Poly1305).
    pub fn take_import(&mut self) -> Option<(Password, CreateSpec)> {
        let form = &mut self.form;
        let password = Password::new(form.password.as_str().as_bytes());
        let mut spec = CreateSpec::standard(password.clone());
        if let Some(params) = Level::High.params() {
            spec.params = params;
        }
        Some((password, spec))
    }

    /// For [`Request::Job`]: the operations, a key file for locks that have one, and a backup
    /// folder to remember (folder, weekly).
    pub fn take_job(&mut self, shown: &Shown) -> Option<Job> {
        let kind = self.form.kind?;
        let form = &mut self.form;
        let secret = |typed: &Typed| Password::new(typed.as_str().as_bytes());
        let mut job = Job::default();
        match kind {
            Open::Params => {
                let params = form.params().ok()?;
                job.ops.push(Op::ChangePassword {
                    current: Some(secret(&form.current)),
                    new: secret(&form.current),
                    params: Some(params),
                    allow_weaker: form.weaker
                        || shown.info.kdf.is_some_and(|now| weaker(params, now)),
                    drop_unavailable: false,
                });
            }
            Open::NewKey => job.ops.push(Op::Rekey {
                current: Some(secret(&form.current)),
                password: secret(&form.current),
                cipher: Some(form.cipher()),
                allow_weaker: false,
                drop_unavailable: false,
            }),
            Open::Password => job.ops.push(Op::ChangePassword {
                current: Some(secret(&form.current)),
                new: secret(&form.password),
                params: None,
                allow_weaker: false,
                drop_unavailable: false,
            }),
            Open::Recovery => job.ops.push(Op::NewRecoveryCode {
                current: Some(secret(&form.current)),
            }),
            Open::Backup => {
                let dir = form.dir.as_str().trim().to_owned();
                job.backup_setting = Some((dir.clone(), form.weekly));
                job.ops.push(Op::Backup {
                    dir: PathBuf::from(dir),
                });
            }
            Open::Factors => match form.factor_job.take()? {
                FactorJob::AddKey => job.ops.push(Op::AddSecurityKey {
                    pin: (!form.pin.is_empty()).then(|| secret(&form.pin)),
                    current: Some(secret(&form.current)),
                    label: String::new(),
                }),
                FactorJob::AddKeyFile => {
                    let path = PathBuf::from(form.key_file.as_str().trim());
                    job.key_file = Some(path.clone());
                    job.ops.push(Op::AddKeyFile {
                        path,
                        current: Some(secret(&form.current)),
                        label: String::new(),
                    });
                }
                FactorJob::Remove(id) => job.ops.push(Op::RemoveLock {
                    id,
                    current: Some(secret(&form.current)),
                }),
                FactorJob::RemoveAll => job.ops.push(Op::RemoveFactors {
                    current: Some(secret(&form.current)),
                    label: String::new(),
                }),
            },
            Open::Create | Open::Restore | Open::Migrate => return None,
        }
        // The key file of the vault's own key file lock, when given: a new vault key seals that
        // lock again (a spare key file then needs it only to check the password).
        if let Some(own) = Some(form.own_key_file.as_str().trim()).filter(|path| !path.is_empty()) {
            job.key_file = Some(PathBuf::from(own));
        }
        Some(job)
    }

    /// For [`Request::Restore`].
    pub fn take_restore(&mut self) -> Option<Restore> {
        let form = &mut self.form;
        let restore = Restore {
            file: PathBuf::from(form.file.as_str().trim()),
            password: (!form.use_code).then(|| Password::new(form.password.as_str().as_bytes())),
            code: form
                .use_code
                .then(|| RecoveryCode::parse(form.code.as_str())),
            key_file: Some(form.key_file.as_str().trim())
                .filter(|path| !path.is_empty())
                .map(PathBuf::from),
            allow_weaker: form.weaker,
        };
        Some(restore)
    }

    /// The application found nothing to run for what the dialog handed over (the vault is
    /// locked, a thread failed).
    pub fn failed(&mut self, text: &str) {
        self.form.waiting = false;
        self.form.error = Some(text.to_owned());
    }

    /// The banner of the Secrets page while a vault of 3.0 waits to be taken over.
    pub fn banner<'a>(&self, shown: &'a Shown) -> Option<Element<'a, Message>> {
        view::banner(shown)
    }

    /// The dialog as a layer over the whole window (`None`: none is open); `room` is the height
    /// of the window, so a tall body scrolls.
    pub fn view<'a>(&'a self, shown: &'a Shown, room: f32) -> Option<Element<'a, Message>> {
        self.form.kind?;
        Some(view::dialog(&self.form, shown, room))
    }
}

/// Two group numbers from the two halves of the code, at random.
fn pick_groups() -> [usize; 2] {
    let bytes: [u8; 2] = crate::modules::secrets::vault2::crypto::random().unwrap_or([3, 5]);
    [usize::from(bytes[0]) % 7, 7 + usize::from(bytes[1]) % 7]
}

/// The operations a dialog hands over.
#[derive(Default)]
pub struct Job {
    pub ops: Vec<Op>,
    pub key_file: Option<PathBuf>,
    pub backup_setting: Option<(String, bool)>,
}

/// What a restore needs.
pub struct Restore {
    pub file: PathBuf,
    pub password: Option<Password>,
    pub code: Option<Result<RecoveryCode, crate::modules::secrets::vault2::Error>>,
    pub key_file: Option<PathBuf>,
    pub allow_weaker: bool,
}

/// The measured time of one set of parameters: `None` if it was not measured yet, `Some(None)`
/// if this device cannot give the memory.
pub fn measured(shown: &Shown, params: KdfParams) -> Option<Option<Duration>> {
    shown
        .calibrated
        .iter()
        .find(|(known, _)| known.mem_kib == params.mem_kib && known.passes == params.passes)
        .map(|(_, time)| *time)
}
