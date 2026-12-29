//! `patina-relay backup` and `restore`: the state folder's data in one file, without the
//! identity key.
//!
//! The file (version 1):
//!
//! ```text
//! "PATINA-RELAY-BACKUP\0"            20 bytes
//! version                            u32, big-endian (1)
//! per file:  1 (u8), path length (u16) and path (UTF-8), data length (u64) and data
//! end:       0 (u8)
//! SHA-384 of everything before       48 bytes
//! ```
//!
//! Paths: `store.json`, `team/log.bin`, `team/pending.json` and
//! `team/objects/<32 hex>/<32 hex>`; nothing else is written or accepted. Everything in it is
//! what the relay stores anyway: hashes, verifiers, the signed team log and end-to-end
//! encrypted objects (see SECURITY.md). The checksum finds damage, it is no signature.

use crate::config::{Storage, MAX_OBJECT_BYTES_CAP};
use crate::store::{check_private_dir, lock_dir, serve_lock, Data, Store, STORE_FILE};
use crate::teamstore::{
    self, parse_id, split_log, TeamStore, LOG_FILE, MAX_LOG_BYTES, MAX_LOG_ENTRY_LEN, MAX_PENDING,
    OBJECTS_DIR, PENDING_FILE, TEAM_DIR,
};
use aws_lc_rs::digest;
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 20] = b"PATINA-RELAY-BACKUP\0";
const VERSION: u32 = 1;
const MAX_STORE_BYTES: u64 = 16 << 20;
const MAX_PENDING_BYTES: u64 = 1 << 20;
/// A restore's staging folder in the state folder once it is complete: from its rename to this
/// name on, the restore counts and is finished (now, or by the next `serve` or `restore`).
const RESTORE_NEW: &str = "restore.new";
/// What a restore moves aside (`team.bak`, `store.json.bak`) until it finished.
const BAK: &str = ".bak";

/// What a backup or restore moved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub log_entries: usize,
    pub objects: usize,
    pub bytes: u64,
    /// Object files a backup left out because they are damaged or larger than an object may
    /// be (their paths in the state folder); the relay does not serve them either.
    pub skipped: Vec<String>,
}

/// What a path in a backup names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    Store,
    Log,
    Pending,
    Object(teamstore::Id, teamstore::Id),
}

impl Item {
    fn parse(path: &str) -> Option<Self> {
        match path {
            "store.json" => Some(Item::Store),
            "team/log.bin" => Some(Item::Log),
            "team/pending.json" => Some(Item::Pending),
            _ => {
                let rest = path.strip_prefix("team/objects/")?;
                let (folder, object) = rest.split_once('/')?;
                Some(Item::Object(parse_id(folder)?, parse_id(object)?))
            }
        }
    }

    fn path(&self) -> String {
        match self {
            Item::Store => STORE_FILE.to_string(),
            Item::Log => format!("{TEAM_DIR}/{LOG_FILE}"),
            Item::Pending => format!("{TEAM_DIR}/{PENDING_FILE}"),
            Item::Object(f, o) => format!(
                "{TEAM_DIR}/{OBJECTS_DIR}/{}/{}",
                teamstore::hex_id(f),
                teamstore::hex_id(o)
            ),
        }
    }

    fn max(&self) -> u64 {
        match self {
            Item::Store => MAX_STORE_BYTES,
            Item::Log => MAX_LOG_BYTES,
            Item::Pending => MAX_PENDING_BYTES,
            Item::Object(..) => MAX_OBJECT_BYTES_CAP as u64,
        }
    }
}

/// The check of the team log before it is restored: the framing, then the whole chain as a
/// client checks it (both signatures of every entry, the links and every rule) against the
/// relay's public key `relay` (from its identity key). A log without the key to check it
/// against is refused unless it is empty.
pub fn verify_log_bytes(
    entries: &[Vec<u8>],
    relay: Option<&patina_link::sign::VerifyingKey>,
) -> Result<(), String> {
    for (i, entry) in entries.iter().enumerate() {
        if entry.is_empty() || entry.len() > MAX_LOG_ENTRY_LEN {
            return Err(format!("team log entry {i}: {} bytes", entry.len()));
        }
    }
    if entries.is_empty() {
        return Ok(());
    }
    let relay = relay.ok_or(
        "the team log cannot be verified without the relay's identity key: put identity.key \
         back into the state folder first",
    )?;
    crate::team::verify_log(relay, entries)
        .map(|_| ())
        .map_err(|e| format!("{e}: the backup's team log is damaged or was changed"))
}

/// Writes and hashes at once.
struct Out {
    file: BufWriter<File>,
    hash: digest::Context,
}

impl Out {
    fn put(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.hash.update(bytes);
        self.file
            .write_all(bytes)
            .map_err(|e| format!("backup: {e}"))
    }

    fn entry(&mut self, item: &Item, data: &[u8]) -> Result<(), String> {
        let path = item.path();
        self.put(&[1])?;
        self.put(&(path.len() as u16).to_be_bytes())?;
        self.put(path.as_bytes())?;
        self.put(&(data.len() as u64).to_be_bytes())?;
        self.put(data)
    }
}

/// Reads a file that must exist (it was listed under the lock).
fn read_listed(path: &Path) -> Result<Vec<u8>, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let mut out = Vec::new();
    file.read_to_end(&mut out)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(out)
}

/// Reads the snapshot of an object (it must exist) and keeps it only if a restore takes it and
/// the relay serves it: at most [`MAX_OBJECT_BYTES_CAP`] bytes and one whole envelope of
/// exactly this folder and object (the rule of `Team::open`). `None` for anything else; an
/// error only if the file cannot be read.
fn read_object(
    path: &Path,
    folder: &teamstore::Id,
    object: &teamstore::Id,
) -> Result<Option<Vec<u8>>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let max = Item::Object(*folder, *object).max();
    let mut out = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let fits =
        out.len() as u64 <= max && crate::team::stored_envelope(folder, object, &out).is_some();
    Ok(fits.then_some(out))
}

fn temp_name(dir: &Path, base: &str) -> PathBuf {
    dir.join(format!(
        ".{base}.{}.tmp",
        crate::codes::hex(crate::codes::random::<6>().as_ref())
    ))
}

/// Whether `name` is one of [`temp_name`]'s names for `base`.
fn is_temp_name(name: &str, base: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|n| n.strip_prefix(base))
        .and_then(|n| n.strip_prefix('.'))
        .and_then(|n| n.strip_suffix(".tmp"))
        .is_some_and(|hex| hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Marks a temporary folder or file of a running backup as in use for as long as the returned
/// handle is open (an exclusive lock on it), so [`remove_stale`] leaves it alone.
fn hold(path: &Path) -> Result<File, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.lock()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(file)
}

/// Removes what backups that were cut off (Ctrl-C, kill, a crash) left in `dir`: the
/// temporary folders (`folders`) or files named for `base` that no running backup holds (see
/// [`hold`]). A snapshot folder keeps old versions of objects alive on disk, outside the
/// storage count. Best effort: what cannot be removed now is tried again the next time.
fn remove_stale(dir: &Path, base: &str, folders: bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if !name.to_str().is_some_and(|n| is_temp_name(n, base)) {
            continue;
        }
        let path = dir.join(&name);
        // Never through a link; only the kind of thing a backup leaves there.
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
        else {
            continue;
        };
        let kind_fits = file
            .metadata()
            .is_ok_and(|m| if folders { m.is_dir() } else { m.is_file() });
        if kind_fits && file.try_lock().is_ok() {
            let _ = if folders {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
    }
}

/// What a backup takes under the lock: the small files' bytes, the log's length then, and the
/// log and the objects as hard links in a snapshot folder (no data is copied under the lock).
struct Snapshot {
    store: Vec<u8>,
    pending: Option<Vec<u8>>,
    log_len: Option<u64>,
    objects: Vec<(teamstore::Id, teamstore::Id)>,
    /// Holds the snapshot folder while the backup runs (see [`hold`]).
    _held: File,
}

/// The snapshot's name of an object.
fn snap_name(folder: &teamstore::Id, object: &teamstore::Id) -> String {
    format!(
        "{}-{}",
        teamstore::hex_id(folder),
        teamstore::hex_id(object)
    )
}

/// Takes the snapshot into the new folder `snap` under the state folder's lock. Objects are
/// only ever replaced by a rename and the log only grows, so the links keep exactly what was
/// there. Snapshot folders of cut-off backups are removed first.
fn snapshot(store: &Store, team: &TeamStore, snap: &Path) -> Result<Snapshot, String> {
    let _lock = store.lock()?;
    remove_stale(store.dir(), "backup", true);
    // Created and held under the lock: a cleanup (which runs under it) never sees it free.
    new_dir(snap)?;
    let held = hold(snap)?;
    // Always a store.json, so a restore always sets one.
    let data = match store.raw_unlocked()? {
        Some(bytes) => bytes,
        None => serde_json::to_vec_pretty(&Data::default()).map_err(|e| e.to_string())?,
    };
    let pending = team.dir().join(PENDING_FILE);
    let pending = pending
        .exists()
        .then(|| read_listed(&pending))
        .transpose()?;
    let link = |from: &Path, name: &str| {
        fs::hard_link(from, snap.join(name)).map_err(|e| format!("{}: {e}", from.display()))
    };
    let log = team.dir().join(LOG_FILE);
    let log_len = if log.exists() {
        link(&log, LOG_FILE)?;
        Some(
            fs::symlink_metadata(snap.join(LOG_FILE))
                .map_err(|e| format!("{}: {e}", log.display()))?
                .len(),
        )
    } else {
        None
    };
    let mut objects = Vec::new();
    for folder in team.folders()? {
        let dir = team
            .dir()
            .join(OBJECTS_DIR)
            .join(teamstore::hex_id(&folder));
        for (object, _) in team.list(&folder)? {
            link(
                &dir.join(teamstore::hex_id(&object)),
                &snap_name(&folder, &object),
            )?;
            objects.push((folder, object));
        }
    }
    Ok(Snapshot {
        store: data,
        pending,
        log_len,
        objects,
        _held: held,
    })
}

/// Writes a backup of the state folder `state` to `target` (replaced atomically, mode 0600).
/// Runs while the relay runs: the state folder's lock is held only for a snapshot (hard links,
/// see [`snapshot`]); the file is written after that, so the relay is not held up.
pub fn backup(state: &Path, target: &Path) -> Result<Summary, String> {
    let store = Store::open(state)?;
    let team = TeamStore::open(state)?;
    let parent = match target.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = target
        .file_name()
        .ok_or("backup: name a file")?
        .to_string_lossy()
        .into_owned();
    // What a cut-off backup to the same file left next to it.
    remove_stale(&parent, &name, false);
    let tmp = temp_name(&parent, &name);
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    if let Err(e) = file.lock() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    let mut out = Out {
        file: BufWriter::new(file),
        hash: digest::Context::new(&digest::SHA384),
    };
    // In the state folder: hard links work only within one file system.
    let snap = temp_name(state, "backup");
    let written = (|| {
        let shot = snapshot(&store, &team, &snap)?;
        let mut summary = Summary::default();
        out.put(MAGIC)?;
        out.put(&VERSION.to_be_bytes())?;
        out.entry(&Item::Store, &shot.store)?;
        summary.bytes += shot.store.len() as u64;
        if let Some(len) = shot.log_len {
            let mut bytes = read_listed(&snap.join(LOG_FILE))?;
            // Entries appended after the snapshot are not part of it.
            bytes.truncate(usize::try_from(len).map_err(|e| e.to_string())?);
            // A damaged log is reported now, not found at the restore.
            summary.log_entries = split_log(&bytes)?.len();
            out.entry(&Item::Log, &bytes)?;
            summary.bytes += bytes.len() as u64;
        }
        if let Some(bytes) = &shot.pending {
            out.entry(&Item::Pending, bytes)?;
            summary.bytes += bytes.len() as u64;
        }
        for (folder, object) in shot.objects {
            let item = Item::Object(folder, object);
            let Some(bytes) =
                read_object(&snap.join(snap_name(&folder, &object)), &folder, &object)?
            else {
                // A restore would refuse the whole file for an oversized one; a damaged one
                // is of no use to anyone. Reported, not copied.
                summary.skipped.push(item.path());
                continue;
            };
            out.entry(&item, &bytes)?;
            summary.objects += 1;
            summary.bytes += bytes.len() as u64;
        }
        out.put(&[0])?;
        let sum = out.hash.clone().finish();
        out.file
            .write_all(sum.as_ref())
            .and_then(|()| out.file.flush())
            .and_then(|()| out.file.get_ref().sync_all())
            .map_err(|e| format!("backup: {e}"))?;
        fs::rename(&tmp, target).map_err(|e| format!("{}: {e}", target.display()))?;
        File::open(&parent)
            .and_then(|d| d.sync_all())
            .map_err(|e| format!("{}: {e}", parent.display()))?;
        Ok(summary)
    })();
    let _ = fs::remove_dir_all(&snap);
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// Reads and hashes at once.
struct In {
    file: BufReader<File>,
    hash: digest::Context,
}

impl In {
    fn take(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0; n];
        self.file
            .read_exact(&mut buf)
            .map_err(|_| "backup file cut off or damaged".to_string())?;
        self.hash.update(&buf);
        Ok(buf)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }
}

/// Creates a 0700 folder that must not exist yet.
fn new_dir(path: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn sync_dir(dir: &Path) -> Result<(), String> {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| format!("{}: {e}", dir.display()))
}

/// Reads the backup into the staging folder `stage` (its `team/`); returns the summary and
/// the bytes of store.json once the checksum and the log verified. Objects beyond the
/// `[storage]` limits of `limits` are refused (the relay would refuse to store them).
fn unpack(
    file: &Path,
    stage: &Path,
    relay: Option<&patina_link::sign::VerifyingKey>,
    limits: &Storage,
) -> Result<(Summary, Vec<u8>), String> {
    let opened = OpenOptions::new()
        .read(true)
        .open(file)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let mut input = In {
        file: BufReader::new(opened),
        hash: digest::Context::new(&digest::SHA384),
    };
    if &input.array::<20>()? != MAGIC {
        return Err("not a patina-relay backup".into());
    }
    let version = u32::from_be_bytes(input.array()?);
    if version != VERSION {
        return Err(format!(
            "backup version {version}: this relay reads version {VERSION}"
        ));
    }
    let team = stage.join(TEAM_DIR);
    new_dir(&team)?;
    new_dir(&team.join(OBJECTS_DIR))?;
    let mut summary = Summary::default();
    let mut seen = std::collections::HashSet::new();
    let mut store = None;
    let mut folders = std::collections::HashSet::new();
    let mut per_folder = std::collections::HashMap::<teamstore::Id, usize>::new();
    let mut object_bytes = 0u64;
    let beyond = |what: &str| {
        format!(
            "the backup holds more than [storage] {what} allows: raise it in the config file \
             to restore it"
        )
    };
    loop {
        match input.array::<1>()?[0] {
            0 => break,
            1 => {}
            _ => return Err("backup file damaged (entry kind)".into()),
        }
        let len = u16::from_be_bytes(input.array()?) as usize;
        let path = String::from_utf8(input.take(len)?)
            .map_err(|_| "backup file damaged (path)".to_string())?;
        // Only the known names: no `..`, no absolute paths, no links, no identity key.
        let item =
            Item::parse(&path).ok_or_else(|| format!("unexpected path in backup: {path:?}"))?;
        if !seen.insert(path.clone()) {
            return Err(format!("{path} twice in the backup"));
        }
        let size = u64::from_be_bytes(input.array()?);
        if size > item.max() {
            return Err(format!("{path}: {size} bytes, more than {}", item.max()));
        }
        let data = input.take(size as usize)?;
        summary.bytes += size;
        match &item {
            Item::Store => {
                serde_json::from_slice::<Data>(&data)
                    .map_err(|e| format!("store.json in the backup: {e}"))?;
                store = Some(data);
            }
            Item::Log => {
                let entries = split_log(&data)?;
                verify_log_bytes(&entries, relay)?;
                summary.log_entries = entries.len();
                write_new(&team.join(LOG_FILE), &data)?;
            }
            Item::Pending => {
                let queue: Vec<teamstore::PendingKey> = serde_json::from_slice(&data)
                    .map_err(|e| format!("pending.json in the backup: {e}"))?;
                if queue.len() > MAX_PENDING {
                    return Err("pending.json in the backup: too long".into());
                }
                write_new(&team.join(PENDING_FILE), &data)?;
            }
            Item::Object(folder, object) => {
                if data.len() > limits.max_object_bytes {
                    return Err(beyond("max_object_bytes"));
                }
                object_bytes += size;
                if object_bytes > limits.max_total_bytes {
                    return Err(beyond("max_total_bytes"));
                }
                let count = per_folder.entry(*folder).or_default();
                *count += 1;
                if *count > limits.max_objects_per_folder {
                    return Err(beyond("max_objects_per_folder"));
                }
                let dir = team.join(OBJECTS_DIR).join(teamstore::hex_id(folder));
                if folders.insert(*folder) {
                    new_dir(&dir)?;
                }
                write_new(&dir.join(teamstore::hex_id(object)), &data)?;
                summary.objects += 1;
            }
        }
    }
    let expected = input.hash.clone().finish();
    let mut sum = [0u8; 48];
    input
        .file
        .read_exact(&mut sum)
        .map_err(|_| "backup file cut off (checksum)".to_string())?;
    let mut rest = [0u8; 1];
    if input.file.read(&mut rest).map_err(|e| e.to_string())? != 0 {
        return Err("backup file has bytes after its end".into());
    }
    if !bool::from(subtle::ConstantTimeEq::ct_eq(&sum[..], expected.as_ref())) {
        return Err("backup file damaged (checksum)".into());
    }
    let store = store.ok_or("the backup has no store.json")?;
    for folder in &folders {
        sync_dir(&team.join(OBJECTS_DIR).join(teamstore::hex_id(folder)))?;
    }
    sync_dir(&team.join(OBJECTS_DIR))?;
    sync_dir(&team)?;
    Ok((summary, store))
}

/// store.json of a backup as it is restored: an admin code in it is dropped, as it may have
/// been used since the backup was taken.
fn without_admin_code(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut data: Data =
        serde_json::from_slice(bytes).map_err(|e| format!("store.json in the backup: {e}"))?;
    data.admin_code = None;
    data.admin_code_expires = None;
    serde_json::to_vec_pretty(&data).map_err(|e| format!("store.json: {e}"))
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn remove_any(path: &Path) -> Result<(), String> {
    let removed = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return Ok(()),
    };
    removed.map_err(|e| format!("{}: {e}", path.display()))
}

/// Finishes a restore that reached its commit point (see [`RESTORE_NEW`]) and removes what
/// restores left behind. Every step can be repeated: a crash anywhere in it is finished by the
/// next call. The caller holds the state folder's lock and the serve lock.
fn finish_unlocked(state: &Path) -> Result<(), String> {
    let new = state.join(RESTORE_NEW);
    if exists(&new) {
        for name in [TEAM_DIR, STORE_FILE] {
            let staged = new.join(name);
            if !exists(&staged) {
                continue; // moved in already
            }
            // The live one aside (it is the old data while the staged one still waits).
            let live = state.join(name);
            let bak = state.join(format!("{name}{BAK}"));
            if exists(&live) {
                remove_any(&bak)?;
                fs::rename(&live, &bak).map_err(|e| format!("{}: {e}", live.display()))?;
            }
            fs::rename(&staged, &live).map_err(|e| format!("{}: {e}", live.display()))?;
        }
        sync_dir(state)?;
        // Empty by now; removed with whatever might be left, so this step never sticks.
        remove_any(&new)?;
        sync_dir(state)?;
    }
    for name in [TEAM_DIR, STORE_FILE] {
        remove_any(&state.join(format!("{name}{BAK}")))?;
    }
    // Staging folders of restores that stopped before their commit point.
    for entry in fs::read_dir(state).map_err(|e| format!("{}: {e}", state.display()))? {
        let name = entry.map_err(|e| e.to_string())?.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with(".restore.") || name.starts_with(".team-old."))
            && name.ends_with(".tmp")
        {
            remove_any(&state.join(&*name))?;
        }
    }
    // Snapshot folders of backups that were cut off (a running backup holds its own).
    remove_stale(state, "backup", true);
    Ok(())
}

/// Finishes a restore that was cut off after its commit point (`serve` runs it before it
/// starts, so a relay never runs on half a restore). Refused while a relay runs.
pub fn finish_restore(state: &Path) -> Result<(), String> {
    let _lock = lock_dir(state)?;
    finish_unlocked(state)
}

/// Restores a backup into the state folder `state`. Refuses a state folder that holds a team
/// (log, objects, pending keys) or invitations and access keys, unless `force`: then they are
/// replaced. Refused while the relay runs (its serve lock). The identity key is left as it is;
/// an admin code is never restored. Objects must fit the `[storage]` limits `limits`.
///
/// Everything is first written to a staging folder in the state folder; renaming it to
/// [`RESTORE_NEW`] is the commit point. Then the old `team/` and `store.json` are moved aside
/// (`.bak`) and the new ones in, and the `.bak` ones are removed once that finished. A crash
/// before the commit point leaves the old state; after it, the restore is finished by the
/// next `serve` or `restore`.
pub fn restore(
    state: &Path,
    file: &Path,
    force: bool,
    limits: &Storage,
) -> Result<Summary, String> {
    let store = Store::open(state)?;
    let _serving = serve_lock(state)?.ok_or(
        "the relay is running on this state folder: stop it first (systemctl stop patina-relay)",
    )?;
    let _lock = lock_dir(state)?;
    finish_unlocked(state)?;
    let team = TeamStore::open(state)?;
    if !force {
        let data = store.raw_unlocked()?.map_or_else(
            || Ok(Data::default()),
            |b| serde_json::from_slice::<Data>(&b).map_err(|e| format!("store: {e}")),
        )?;
        if !data.invites.is_empty() || !data.keys.is_empty() || !team.is_empty_unlocked()? {
            return Err(
                "the state folder already holds invitations, access keys or a team: \
                 restore with --force to replace them"
                    .into(),
            );
        }
    }
    // The identity key stays where it is; it checks the log of the backup.
    let relay = match fs::read(state.join(crate::identity::IDENTITY_FILE)) {
        Ok(bytes) => Some(
            crate::identity::Identity::from_file(&zeroize::Zeroizing::new(bytes))?
                .key()
                .verifying_key(),
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("identity key: {e}")),
    };
    let stage = temp_name(state, "restore");
    new_dir(&stage)?;
    let result = (|| {
        let (summary, store_bytes) = unpack(file, &stage, relay.as_ref(), limits)?;
        write_new(&stage.join(STORE_FILE), &without_admin_code(&store_bytes)?)?;
        sync_dir(&stage)?;
        // The commit point.
        fs::rename(&stage, state.join(RESTORE_NEW))
            .map_err(|e| format!("{}: {e}", state.display()))?;
        sync_dir(state)?;
        finish_unlocked(state).map_err(|e| {
            format!("{e}: the restore is not finished yet; the next serve or restore does it")
        })?;
        check_private_dir(&state.join(TEAM_DIR))?;
        Ok(summary)
    })();
    let _ = fs::remove_dir_all(&stage);
    team.forget_cached();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Storage;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!(
            "patina-relay-backup-{tag}-{}-{}",
            std::process::id(),
            crate::codes::hex(crate::codes::random::<6>().as_ref())
        ));
        fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }

    /// The stored bytes of a real envelope (sealed and signed by a throwaway key) of exactly
    /// `folder` and `object`, as `Team::open` serves and a backup takes them.
    fn sealed(folder: teamstore::Id, object: teamstore::Id, body: &[u8]) -> Vec<u8> {
        use patina_link::team::crypto::{Envelope, FolderKey, Kind, Plaintext};
        let plain = Plaintext {
            kind: Kind::Snippet,
            name: "n".into(),
            body: body.to_vec().into(),
        };
        let writer = patina_link::AccessKey::generate().unwrap();
        let key = FolderKey::generate().unwrap();
        Envelope::seal(&writer, &key, &[0; 48], folder, object, 1, 0, &plain)
            .unwrap()
            .encode()
    }

    /// A real team log of two entries (genesis, settings) of a new relay identity, written
    /// to `state` with the identity key.
    pub(crate) fn real_log(state: &Path) -> crate::identity::Identity {
        use patina_link::team::{genesis_prev, relay_fingerprint, Action, Proposal, Settings};
        let identity = crate::identity::Identity::generate().unwrap();
        fs::write(
            state.join(crate::identity::IDENTITY_FILE),
            &*identity.to_file(),
        )
        .unwrap();
        let relay = identity.key().verifying_key();
        let fp = relay_fingerprint(&relay);
        let admin = patina_link::AccessKey::generate().unwrap();
        let team = TeamStore::open(state).unwrap();
        let mut prev = genesis_prev(&relay);
        let settings = Settings {
            members_can_approve: true,
            ..Settings::default()
        };
        let actions = [
            Action::Genesis {
                settings: Settings::default(),
            },
            Action::SetSettings { settings },
        ];
        for (seq, action) in actions.into_iter().enumerate() {
            let entry =
                Proposal::sign_as_actor(&admin, &fp, seq as u64, prev, crate::store::now(), action)
                    .unwrap()
                    .countersign(identity.key())
                    .unwrap();
            prev = entry.hash();
            team.append(&entry.encode()).unwrap();
        }
        identity
    }

    /// A state folder with keys, a log, a queue and objects in two folders.
    fn filled(root: &Path) -> PathBuf {
        let state = root.join("state");
        let store = Store::open(&state).unwrap();
        store.invite("laptop", 3600, 1).unwrap();
        store.new_admin_code().unwrap();
        real_log(&state);
        let team = TeamStore::open(&state).unwrap();
        team.add_pending(&[4; 32], "phone").unwrap();
        let limits = Storage::default();
        for (folder, object, body) in [
            ([1; 16], [1; 16], &b"one"[..]),
            ([1; 16], [2; 16], b"two"),
            ([2; 16], [3; 16], &[9; 5000]),
        ] {
            team.put(&folder, &object, &sealed(folder, object, body), &limits)
                .unwrap();
        }
        state
    }

    #[test]
    fn a_backup_restores_into_an_empty_relay() {
        let root = temp("roundtrip");
        let state = filled(&root.0);
        let file = root.0.join("relay.backup");
        let summary = backup(&state, &file).unwrap();
        assert_eq!((summary.log_entries, summary.objects), (2, 3));
        let bytes = fs::read(&file).unwrap();
        let identity = fs::read(state.join(crate::identity::IDENTITY_FILE)).unwrap();
        let seed = &identity[identity.len() - 32..];
        assert!(
            !bytes.windows(seed.len()).any(|w| w == seed),
            "the identity key"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );

        let fresh = root.0.join("fresh");
        Store::open(&fresh).unwrap().new_admin_code().unwrap();
        // Without the identity key the log cannot be checked: refused.
        let err = restore(&fresh, &file, false, &Storage::default()).unwrap_err();
        assert!(err.contains("identity key"), "{err}");
        // Another relay's identity: the log does not verify.
        let elsewhere = root.0.join("elsewhere");
        Store::open(&elsewhere).unwrap();
        real_log(&elsewhere);
        fs::copy(
            root.0
                .join("elsewhere")
                .join(crate::identity::IDENTITY_FILE),
            fresh.join(crate::identity::IDENTITY_FILE),
        )
        .unwrap();
        let err = restore(&fresh, &file, false, &Storage::default()).unwrap_err();
        assert!(err.contains("damaged or was changed"), "{err}");
        fs::write(fresh.join(crate::identity::IDENTITY_FILE), &identity).unwrap();
        let restored = restore(&fresh, &file, false, &Storage::default()).unwrap();
        assert_eq!(restored, summary);
        let (a, b) = (Store::open(&state).unwrap(), Store::open(&fresh).unwrap());
        let (a, b) = (a.read().unwrap(), b.read().unwrap());
        assert_eq!((a.invites, a.keys), (b.invites, b.keys));
        // The backup's admin code (it may have been used since) and the one the fresh relay
        // had: neither works after the restore.
        assert!(a.admin_code.is_some());
        assert_eq!((b.admin_code, b.admin_code_expires), (None, None));
        let (ta, tb) = (
            TeamStore::open(&state).unwrap(),
            TeamStore::open(&fresh).unwrap(),
        );
        assert_eq!(ta.load().unwrap(), tb.load().unwrap());
        assert_eq!(ta.pending().unwrap(), tb.pending().unwrap());
        assert_eq!(tb.folders().unwrap(), vec![[1; 16], [2; 16]]);
        for (folder, object) in [([1; 16], [1; 16]), ([1; 16], [2; 16]), ([2; 16], [3; 16])] {
            let got = tb.get(&folder, &object).unwrap().unwrap();
            assert_eq!(got, ta.get(&folder, &object).unwrap().unwrap());
        }
        assert_eq!(tb.total_bytes().unwrap(), ta.total_bytes().unwrap());
        assert_eq!(
            fs::read(fresh.join(crate::identity::IDENTITY_FILE)).unwrap(),
            identity
        );
        // Nothing of the staging stays behind.
        let names: Vec<String> = fs::read_dir(&fresh)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.') || n.ends_with(BAK) || n == RESTORE_NEW)
            .collect();
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn a_restore_is_refused_while_the_relay_runs() {
        let root = temp("running");
        let state = filled(&root.0);
        let file = root.0.join("b");
        backup(&state, &file).unwrap();
        let serving = serve_lock(&state).unwrap().unwrap();
        let err = restore(&state, &file, true, &Storage::default()).unwrap_err();
        assert!(err.contains("relay is running"), "{err}");
        // A backup works while it runs.
        backup(&state, &root.0.join("c")).unwrap();
        drop(serving);
        restore(&state, &file, true, &Storage::default()).unwrap();
    }

    #[test]
    fn a_restore_keeps_to_the_storage_limits() {
        let root = temp("limits");
        let state = filled(&root.0);
        let file = root.0.join("b");
        backup(&state, &file).unwrap();
        let target = root.0.join("target");
        Store::open(&target).unwrap();
        fs::copy(
            state.join(crate::identity::IDENTITY_FILE),
            target.join(crate::identity::IDENTITY_FILE),
        )
        .unwrap();
        // The objects: two small ones in folder 1, one larger in folder 2.
        let team = TeamStore::open(&state).unwrap();
        let sizes: Vec<u64> = [[1; 16], [2; 16]]
            .iter()
            .flat_map(|f| team.list(f).unwrap())
            .map(|(_, size)| size)
            .collect();
        let largest = *sizes.iter().max().unwrap();
        let total: u64 = sizes.iter().sum();
        let largest = usize::try_from(largest).unwrap();
        for (limits, what) in [
            (
                Storage {
                    max_object_bytes: largest - 1,
                    ..Storage::default()
                },
                "max_object_bytes",
            ),
            (
                Storage {
                    max_total_bytes: total - 1,
                    ..Storage::default()
                },
                "max_total_bytes",
            ),
            (
                Storage {
                    max_objects_per_folder: 1,
                    ..Storage::default()
                },
                "max_objects_per_folder",
            ),
        ] {
            let err = restore(&target, &file, false, &limits).unwrap_err();
            assert!(err.contains(what), "{what}: {err}");
            assert!(TeamStore::open(&target).unwrap().is_empty().unwrap());
        }
        let exact = Storage {
            max_object_bytes: largest,
            max_total_bytes: total,
            max_objects_per_folder: 2,
            ..Storage::default()
        };
        assert_eq!(restore(&target, &file, false, &exact).unwrap().objects, 3);
    }

    /// Runs a restore of `file` into `state` up to its commit point and stops there, as a
    /// crash would.
    fn commit_only(state: &Path, file: &Path) {
        let identity = fs::read(state.join(crate::identity::IDENTITY_FILE)).unwrap();
        let relay = crate::identity::Identity::from_file(&zeroize::Zeroizing::new(identity))
            .unwrap()
            .key()
            .verifying_key();
        let stage = temp_name(state, "restore");
        new_dir(&stage).unwrap();
        let (_, bytes) = unpack(file, &stage, Some(&relay), &Storage::default()).unwrap();
        write_new(
            &stage.join(STORE_FILE),
            &without_admin_code(&bytes).unwrap(),
        )
        .unwrap();
        fs::rename(&stage, state.join(RESTORE_NEW)).unwrap();
    }

    #[test]
    fn a_backup_leaves_out_damaged_objects_and_still_restores() {
        let root = temp("damaged");
        let state = filled(&root.0);
        let dir = state
            .join(TEAM_DIR)
            .join(OBJECTS_DIR)
            .join(teamstore::hex_id(&[1; 16]));
        let good = fs::read(dir.join(teamstore::hex_id(&[1; 16]))).unwrap();
        // Garbage, a whole envelope under another object's name, a file beyond any object
        // size (a restore refuses the whole backup for that) and one at that size that is no
        // envelope: none is served by the relay, none goes into the backup.
        let cap = MAX_OBJECT_BYTES_CAP;
        let bad: [(teamstore::Id, Vec<u8>); 4] = [
            ([7; 16], b"garbage".to_vec()),
            ([8; 16], good),
            ([9; 16], vec![0; cap + 1]),
            ([10; 16], vec![0; cap]),
        ];
        for (object, bytes) in &bad {
            fs::write(dir.join(teamstore::hex_id(object)), bytes).unwrap();
        }
        let file = root.0.join("b");
        let summary = backup(&state, &file).unwrap();
        assert_eq!((summary.log_entries, summary.objects), (2, 3));
        let left_out: Vec<String> = bad
            .iter()
            .map(|(object, _)| Item::Object([1; 16], *object).path())
            .collect();
        assert_eq!(summary.skipped, left_out);
        // The backup restores, with the good objects only.
        let fresh = root.0.join("fresh");
        Store::open(&fresh).unwrap();
        fs::copy(
            state.join(crate::identity::IDENTITY_FILE),
            fresh.join(crate::identity::IDENTITY_FILE),
        )
        .unwrap();
        let restored = restore(&fresh, &file, false, &Storage::default()).unwrap();
        assert_eq!(restored.objects, 3);
        assert!(restored.skipped.is_empty());
        let tb = TeamStore::open(&fresh).unwrap();
        let ids: Vec<teamstore::Id> = tb
            .list(&[1; 16])
            .unwrap()
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert_eq!(ids, vec![[1; 16], [2; 16]]);
    }

    #[test]
    fn a_cut_off_restore_is_finished_or_never_seen() {
        let root = temp("crash");
        let state = filled(&root.0);
        let file = root.0.join("b");
        backup(&state, &file).unwrap();
        let team = TeamStore::open(&state).unwrap();
        let limits = Storage::default();
        let keys = |state: &Path| Store::open(state).unwrap().read().unwrap().invites.len();

        // Cut off before the commit point: a staging folder stays, the old state is untouched
        // and the leftover is removed.
        team.put(&[5; 16], &[5; 16], b"after", &limits).unwrap();
        let stage = temp_name(&state, "restore");
        new_dir(&stage).unwrap();
        new_dir(&stage.join(TEAM_DIR)).unwrap();
        finish_restore(&state).unwrap();
        assert!(!exists(&stage));
        assert_eq!(team.list(&[5; 16]).unwrap().len(), 1);

        // Cut off after the commit point, at each step of the swap: finished by the next run.
        for step in 0..4 {
            commit_only(&state, &file);
            let new = state.join(RESTORE_NEW);
            if step >= 1 {
                fs::rename(state.join(TEAM_DIR), state.join("team.bak")).unwrap();
            }
            if step >= 2 {
                fs::rename(new.join(TEAM_DIR), state.join(TEAM_DIR)).unwrap();
                fs::rename(state.join(STORE_FILE), state.join("store.json.bak")).unwrap();
            }
            if step >= 3 {
                fs::rename(new.join(STORE_FILE), state.join(STORE_FILE)).unwrap();
            }
            finish_restore(&state).unwrap();
            for gone in [RESTORE_NEW, "team.bak", "store.json.bak"] {
                assert!(!exists(&state.join(gone)), "step {step}: {gone}");
            }
            let restored = TeamStore::open(&state).unwrap();
            assert!(restored.list(&[5; 16]).unwrap().is_empty(), "step {step}");
            assert_eq!(restored.load().unwrap().len(), 2);
            assert_eq!(keys(&state), 1);
            assert!(!Store::open(&state).unwrap().admin_code_open().unwrap());
            restored.put(&[5; 16], &[5; 16], b"again", &limits).unwrap();
        }
    }

    #[test]
    fn a_backup_snapshot_is_kept_while_the_relay_goes_on() {
        let root = temp("snapshot");
        let state = filled(&root.0);
        let store = Store::open(&state).unwrap();
        let team = TeamStore::open(&state).unwrap();
        let snap = temp_name(&state, "backup");
        let (one, two) = (
            team.get(&[1; 16], &[1; 16]).unwrap().unwrap(),
            team.get(&[1; 16], &[2; 16]).unwrap().unwrap(),
        );
        let shot = snapshot(&store, &team, &snap).unwrap();
        // The lock is free again: the relay goes on while the file is written.
        let limits = Storage::default();
        team.put(&[1; 16], &[1; 16], b"changed", &limits).unwrap();
        team.put(&[6; 16], &[6; 16], b"new", &limits).unwrap();
        assert!(team.delete(&[1; 16], &[2; 16]).unwrap());
        let log = fs::read(team.dir().join(LOG_FILE)).unwrap();
        let entries = split_log(&log).unwrap();
        team.append(&entries[1]).unwrap();
        // What was there at the snapshot, nothing else.
        assert_eq!(shot.objects.len(), 3);
        assert_eq!(
            fs::read(snap.join(snap_name(&[1; 16], &[1; 16]))).unwrap(),
            one
        );
        assert_eq!(
            fs::read(snap.join(snap_name(&[1; 16], &[2; 16]))).unwrap(),
            two
        );
        assert_eq!(shot.log_len, Some(log.len() as u64));
        assert!(fs::metadata(snap.join(LOG_FILE)).unwrap().len() > log.len() as u64);
        fs::remove_dir_all(&snap).unwrap();
        // A whole backup leaves no snapshot behind.
        backup(&state, &root.0.join("b")).unwrap();
        let left: Vec<_> = fs::read_dir(&state)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".backup.")
            })
            .collect();
        assert!(left.is_empty());
    }

    #[test]
    fn what_cut_off_backups_left_is_removed_but_not_what_a_running_one_holds() {
        let root = temp("stale");
        let state = filled(&root.0);
        assert!(is_temp_name(".backup.0123456789ab.tmp", "backup"));
        for name in [
            ".backup.0123456789a.tmp",
            ".backup.0123456789abc.tmp",
            ".backup.0123456789ag.tmp",
            "backup.0123456789ab.tmp",
            ".backup.0123456789ab",
            ".restore.0123456789ab.tmp",
        ] {
            assert!(!is_temp_name(name, "backup"), "{name}");
        }
        // A cut-off backup: its snapshot folder (with links) and the file next to the target.
        let stale = temp_name(&state, "backup");
        new_dir(&stale).unwrap();
        fs::write(stale.join(LOG_FILE), b"old").unwrap();
        let target = root.0.join("relay.backup");
        let stale_file = temp_name(&root.0, "relay.backup");
        fs::write(&stale_file, b"half").unwrap();
        // A running backup holds its own; a folder of another name is never touched.
        let running = temp_name(&state, "backup");
        new_dir(&running).unwrap();
        let held = hold(&running).unwrap();
        let running_file = temp_name(&root.0, "relay.backup");
        fs::write(&running_file, b"busy").unwrap();
        let held_file = hold(&running_file).unwrap();
        let other = root.0.join(".other.0123456789ab.tmp");
        fs::write(&other, b"x").unwrap();
        backup(&state, &target).unwrap();
        assert!(!exists(&stale) && !exists(&stale_file));
        assert!(exists(&running) && exists(&running_file) && exists(&other));
        // Once it ended (or was killed), the next serve removes its folder.
        drop((held, held_file));
        finish_restore(&state).unwrap();
        assert!(!exists(&running));
    }

    #[test]
    fn the_container_profile_allows_what_backup_and_restore_need() {
        let profile: serde_json::Value =
            serde_json::from_str(include_str!("../seccomp.json")).unwrap();
        let allowed: Vec<&str> = profile["syscalls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["action"] == "SCMP_ACT_ALLOW")
            .flat_map(|s| s["names"].as_array().unwrap())
            .map(|n| n.as_str().unwrap())
            .collect();
        // Hard links for the snapshot (std's hard_link is linkat on Linux), folders removed
        // (remove_dir_all is unlinkat with AT_REMOVEDIR), the locks, renames and syncs.
        for call in [
            "linkat",
            "unlinkat",
            "flock",
            "rename",
            "renameat",
            "renameat2",
            "fsync",
            "mkdir",
            "mkdirat",
            "getdents64",
        ] {
            assert!(allowed.contains(&call), "{call}");
        }
        // Nothing calls the old forms: the profile stays minimal.
        for call in ["link", "rmdir"] {
            assert!(!allowed.contains(&call), "{call}");
        }
        // A restore whose staging folder still holds something after the swap finishes all
        // the same (it never sticks on one step, so `serve` cannot fail on it forever).
        let root = temp("sticky");
        let state = filled(&root.0);
        let file = root.0.join("b");
        backup(&state, &file).unwrap();
        commit_only(&state, &file);
        fs::write(state.join(RESTORE_NEW).join("leftover"), b"x").unwrap();
        finish_restore(&state).unwrap();
        assert!(!exists(&state.join(RESTORE_NEW)));
        finish_restore(&state).unwrap();
    }

    #[test]
    fn a_restore_into_a_used_relay_needs_force() {
        let root = temp("force");
        let state = filled(&root.0);
        let file = root.0.join("b");
        backup(&state, &file).unwrap();
        let other = root.0.join("other");
        let team = {
            Store::open(&other).unwrap();
            TeamStore::open(&other).unwrap()
        };
        fs::copy(
            state.join(crate::identity::IDENTITY_FILE),
            other.join(crate::identity::IDENTITY_FILE),
        )
        .unwrap();
        team.put(&[7; 16], &[7; 16], b"mine", &Storage::default())
            .unwrap();
        let err = restore(&other, &file, false, &Storage::default()).unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert_eq!(team.list(&[7; 16]).unwrap().len(), 1);
        restore(&other, &file, true, &Storage::default()).unwrap();
        // Replaced, not merged.
        let team = TeamStore::open(&other).unwrap();
        assert!(team.list(&[7; 16]).unwrap().is_empty());
        assert_eq!(team.load().unwrap().len(), 2);
    }

    /// A backup file with these entries and a valid checksum.
    fn forge(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&VERSION.to_be_bytes());
        for (path, data) in entries {
            out.push(1);
            out.extend_from_slice(&(path.len() as u16).to_be_bytes());
            out.extend_from_slice(path.as_bytes());
            out.extend_from_slice(&(data.len() as u64).to_be_bytes());
            out.extend_from_slice(data);
        }
        out.push(0);
        let sum = digest::digest(&digest::SHA384, &out);
        out.extend_from_slice(sum.as_ref());
        out
    }

    #[test]
    fn foreign_paths_and_damage_are_refused_before_anything_changes() {
        let root = temp("refuse");
        let state = root.0.join("state");
        Store::open(&state).unwrap();
        let file = root.0.join("evil");
        let store = br#"{"invites":[],"keys":[]}"#;
        for bad in [
            "../store.json",
            "/etc/passwd",
            "identity.key",
            "team/objects/../../identity.key",
            "team/objects/0101/0202",
            "team/objects/ABABABABABABABABABABABABABABABAB/abababababababababababababababab",
            "team/log.bin/x",
            "team//log.bin",
        ] {
            fs::write(&file, forge(&[("store.json", store), (bad, b"x")])).unwrap();
            let err = restore(&state, &file, false, &Storage::default()).unwrap_err();
            assert!(err.contains("unexpected path"), "{bad}: {err}");
        }
        // Twice the same file, a damaged log, no store.json, a broken checksum, a cut-off file.
        let good = forge(&[("store.json", store), ("team/pending.json", b"[]")]);
        for (bytes, what) in [
            (
                forge(&[("store.json", store), ("store.json", store)]),
                "twice",
            ),
            (
                forge(&[("store.json", store), ("team/log.bin", &[0, 0, 0, 9, 1])]),
                "damaged",
            ),
            (forge(&[("team/log.bin", &[0, 0, 0, 1, 7])]), "identity key"),
            (forge(&[("team/pending.json", b"[]")]), "no store.json"),
            (
                {
                    let mut b = good.clone();
                    let at = b.len() - 10;
                    b[at] ^= 1;
                    b
                },
                "damaged",
            ),
            (good[..good.len() - 1].to_vec(), "cut off"),
        ] {
            fs::write(&file, bytes).unwrap();
            let err = restore(&state, &file, false, &Storage::default()).unwrap_err();
            assert!(err.contains(what), "{what}: {err}");
            assert!(TeamStore::open(&state).unwrap().is_empty().unwrap());
        }
        fs::write(&file, &good).unwrap();
        let summary = restore(&state, &file, false, &Storage::default()).unwrap();
        assert_eq!(summary.log_entries, 0);
    }

    #[test]
    fn a_manipulated_team_log_is_never_restored() {
        let root = temp("tamper");
        let state = root.0.join("state");
        Store::open(&state).unwrap();
        real_log(&state);
        let log = fs::read(state.join(TEAM_DIR).join(LOG_FILE)).unwrap();
        let store = br#"{"invites":[],"keys":[]}"#;
        let target = root.0.join("target");
        Store::open(&target).unwrap();
        fs::copy(
            state.join(crate::identity::IDENTITY_FILE),
            target.join(crate::identity::IDENTITY_FILE),
        )
        .unwrap();
        let file = root.0.join("b");
        let entries = split_log(&log).unwrap();
        let first = 4 + entries[0].len();
        // One flipped bit in the second entry (its time); the second entry alone; the first
        // twice.
        let mut flipped = log.clone();
        flipped[first + 4 + 8 + 48 + 7] ^= 1;
        let mut twice = log[..first].to_vec();
        twice.extend_from_slice(&log[..first]);
        for (bad, what) in [
            (flipped, "refused"),
            (log[first..].to_vec(), "refused"),
            (twice, "refused"),
        ] {
            fs::write(
                &file,
                forge(&[("store.json", store), ("team/log.bin", &bad)]),
            )
            .unwrap();
            let err = restore(&target, &file, false, &Storage::default()).unwrap_err();
            assert!(err.contains(what) && err.contains("changed"), "{err}");
            assert!(TeamStore::open(&target).unwrap().is_empty().unwrap());
        }
        fs::write(
            &file,
            forge(&[("store.json", store), ("team/log.bin", &log)]),
        )
        .unwrap();
        assert_eq!(
            restore(&target, &file, false, &Storage::default())
                .unwrap()
                .log_entries,
            2
        );
    }
}
