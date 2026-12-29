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

use crate::config::MAX_OBJECT_BYTES_CAP;
use crate::store::{check_private_dir, lock_dir, Data, Store, STORE_FILE};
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

/// What a backup or restore moved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub log_entries: usize,
    pub objects: usize,
    pub bytes: u64,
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

fn temp_name(dir: &Path, base: &str) -> PathBuf {
    dir.join(format!(
        ".{base}.{}.tmp",
        crate::codes::hex(crate::codes::random::<6>().as_ref())
    ))
}

/// Writes a backup of the state folder `state` to `target` (replaced atomically, mode 0600).
/// Runs while the relay runs: the state folder's lock holds changes back meanwhile.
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
    let tmp = temp_name(&parent, &name);
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    let mut out = Out {
        file: BufWriter::new(file),
        hash: digest::Context::new(&digest::SHA384),
    };
    let written = (|| {
        let mut summary = Summary::default();
        let _lock = store.lock()?;
        out.put(MAGIC)?;
        out.put(&VERSION.to_be_bytes())?;
        // Always a store.json, so a restore always sets one.
        let data = match store.raw_unlocked()? {
            Some(bytes) => bytes,
            None => serde_json::to_vec_pretty(&Data::default()).map_err(|e| e.to_string())?,
        };
        out.entry(&Item::Store, &data)?;
        summary.bytes += data.len() as u64;
        let log = team.dir().join(LOG_FILE);
        if log.exists() {
            let bytes = read_listed(&log)?;
            // A damaged log is reported now, not found at the restore.
            summary.log_entries = split_log(&bytes)?.len();
            out.entry(&Item::Log, &bytes)?;
            summary.bytes += bytes.len() as u64;
        }
        let pending = team.dir().join(PENDING_FILE);
        if pending.exists() {
            let bytes = read_listed(&pending)?;
            out.entry(&Item::Pending, &bytes)?;
            summary.bytes += bytes.len() as u64;
        }
        for folder in team.folders()? {
            for (object, _) in team.list(&folder)? {
                let bytes = team
                    .get(&folder, &object)?
                    .ok_or("an object vanished under the lock")?;
                out.entry(&Item::Object(folder, object), &bytes)?;
                summary.objects += 1;
                summary.bytes += bytes.len() as u64;
            }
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

/// Reads the backup into the staging folder `stage` (its `team/` and `store.json`); returns
/// the summary and the bytes of store.json once the checksum and the log verified.
fn unpack(
    file: &Path,
    stage: &Path,
    relay: Option<&patina_link::sign::VerifyingKey>,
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
                let dir = team.join(OBJECTS_DIR).join(teamstore::hex_id(folder));
                if folders.insert(*folder) {
                    new_dir(&dir)?;
                }
                *per_folder.entry(*folder).or_default() += 1;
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

/// Restores a backup into the state folder `state`. Refuses a state folder that holds a team
/// (log, objects, pending keys) or invitations and access keys, unless `force`: then they are
/// replaced. Stop the relay first. The identity key is left as it is.
pub fn restore(state: &Path, file: &Path, force: bool) -> Result<Summary, String> {
    let store = Store::open(state)?;
    let team = TeamStore::open(state)?;
    let _lock = lock_dir(state)?;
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
        let (summary, store_bytes) = unpack(file, &stage, relay.as_ref())?;
        // The swap: the old team folder aside, the new one in, then store.json.
        let live = state.join(TEAM_DIR);
        let old = temp_name(state, "team-old");
        fs::rename(&live, &old).map_err(|e| format!("{}: {e}", live.display()))?;
        if let Err(e) = fs::rename(stage.join(TEAM_DIR), &live) {
            let _ = fs::rename(&old, &live);
            return Err(format!("{}: {e}", live.display()));
        }
        store.replace_unlocked(&store_bytes)?;
        sync_dir(state)?;
        let _ = fs::remove_dir_all(&old);
        check_private_dir(&live)?;
        Ok(summary)
    })();
    let _ = fs::remove_dir_all(&stage);
    team.forget_total();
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
        team.put(&[1; 16], &[1; 16], b"one", &limits).unwrap();
        team.put(&[1; 16], &[2; 16], b"two", &limits).unwrap();
        team.put(&[2; 16], &[3; 16], &[9; 5000], &limits).unwrap();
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
        let err = restore(&fresh, &file, false).unwrap_err();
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
        let err = restore(&fresh, &file, false).unwrap_err();
        assert!(err.contains("damaged or was changed"), "{err}");
        fs::write(fresh.join(crate::identity::IDENTITY_FILE), &identity).unwrap();
        let restored = restore(&fresh, &file, false).unwrap();
        assert_eq!(restored, summary);
        let (a, b) = (Store::open(&state).unwrap(), Store::open(&fresh).unwrap());
        assert_eq!(a.read().unwrap(), b.read().unwrap());
        let (ta, tb) = (
            TeamStore::open(&state).unwrap(),
            TeamStore::open(&fresh).unwrap(),
        );
        assert_eq!(ta.load().unwrap(), tb.load().unwrap());
        assert_eq!(ta.pending().unwrap(), tb.pending().unwrap());
        assert_eq!(tb.folders().unwrap(), vec![[1; 16], [2; 16]]);
        assert_eq!(tb.get(&[2; 16], &[3; 16]).unwrap().unwrap(), vec![9; 5000]);
        assert_eq!(tb.total_bytes().unwrap(), 5006);
        assert_eq!(
            fs::read(fresh.join(crate::identity::IDENTITY_FILE)).unwrap(),
            identity
        );
        // Nothing of the staging stays behind.
        let names: Vec<String> = fs::read_dir(&fresh)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(names.is_empty(), "{names:?}");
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
        let err = restore(&other, &file, false).unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert_eq!(team.list(&[7; 16]).unwrap().len(), 1);
        restore(&other, &file, true).unwrap();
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
            let err = restore(&state, &file, false).unwrap_err();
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
            let err = restore(&state, &file, false).unwrap_err();
            assert!(err.contains(what), "{what}: {err}");
            assert!(TeamStore::open(&state).unwrap().is_empty().unwrap());
        }
        fs::write(&file, &good).unwrap();
        let summary = restore(&state, &file, false).unwrap();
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
            let err = restore(&target, &file, false).unwrap_err();
            assert!(err.contains(what) && err.contains("changed"), "{err}");
            assert!(TeamStore::open(&target).unwrap().is_empty().unwrap());
        }
        fs::write(
            &file,
            forge(&[("store.json", store), ("team/log.bin", &log)]),
        )
        .unwrap();
        assert_eq!(restore(&target, &file, false).unwrap().log_entries, 2);
    }
}
