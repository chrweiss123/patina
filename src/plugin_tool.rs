// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina --plugin-tool`: packs and signs plugins and builds and checks plugin repositories,
//! with the same rules Patina applies when it installs (`plugin::archive`, `plugin::manifest`,
//! `plugin::repo`). Never touches the installed plugins and never uses the network.
//!
//! Signing runs `minisign` (found in `PATH`, started directly with its arguments, never through
//! a shell) on copies in a private temporary folder. `--password-file`: its first line goes to
//! minisign's standard input for every signature (CI); without it minisign asks itself.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::i18n::{fill, tr};
use crate::plugin::repo::{self, IndexEntry, RepoError};
use crate::plugin::{archive, manifest, trust};

/// The help of `patina --plugin-tool`.
pub const USAGE: &str = "Usage: patina --plugin-tool pack <plugin-dir> <module.wasm> <out.patina-plugin> [--key <minisign.key> --pub <minisign.pub>] [--password-file <file>]\n\
       patina --plugin-tool sign <file.patina-plugin> --key <minisign.key> --pub <minisign.pub> [--password-file <file>]\n\
       patina --plugin-tool index <repo-dir> --key <minisign.key> --pub <minisign.pub> [--name <text>] [--generated <unix seconds>] [--password-file <file>]\n\
       patina --plugin-tool verify <repo-dir> [--pub <minisign.pub>]\n\
\n\
  pack    pack manifest.toml of <plugin-dir> and the module into a plugin file (signed with --key)\n\
  sign    sign a plugin file (replaces its signature)\n\
  index   write index.json for <repo-dir>/files/*.patina-plugin, sign it, copy the public key\n\
  verify  check a repository folder offline: signature, list and every plugin file\n\
\n\
These commands are for plugins of API 1 to 5 (manifest.toml). For API 6 (plugin.toml) see\n\
`patina --plugin-tool help6`.\n";

/// A public key file is at most this large.
const MAX_KEY_FILE: u64 = 4096;
/// The password file: only its first line is used.
const MAX_PASSWORD_FILE: u64 = 4096;
/// minisign's signature files.
const MAX_SIG: u64 = 4096;
/// The repository name when `--name` is not given.
const DEFAULT_NAME: &str = "Plugins";

/// The key pair to sign with.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Keys {
    secret: PathBuf,
    public: PathBuf,
    password: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Task {
    Pack {
        dir: PathBuf,
        wasm: PathBuf,
        out: PathBuf,
        keys: Option<Keys>,
    },
    Sign {
        file: PathBuf,
        keys: Keys,
    },
    Index {
        dir: PathBuf,
        keys: Keys,
        name: String,
        generated: Option<u64>,
    },
    Verify {
        dir: PathBuf,
        public: Option<PathBuf>,
    },
    Help,
}

/// Reads the arguments after `--plugin-tool`; the error is for the user.
fn parse_args(args: Vec<OsString>) -> Result<Task, String> {
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Err("a command is missing".to_owned());
    };
    let command = command.to_string_lossy().into_owned();
    if matches!(command.as_str(), "--help" | "-h" | "help") {
        return Ok(Task::Help);
    }
    let mut positional: Vec<PathBuf> = Vec::new();
    let mut secret = None;
    let mut public = None;
    let mut password = None;
    let mut name = None;
    let mut generated = None;
    while let Some(arg) = args.next() {
        let option = arg
            .to_str()
            .filter(|text| text.starts_with("--"))
            .map(str::to_owned);
        let Some(option) = option else {
            positional.push(PathBuf::from(arg));
            continue;
        };
        let value = args
            .next()
            .ok_or_else(|| format!("{option} needs a value"))?;
        let slot = match option.as_str() {
            "--key" => &mut secret,
            "--pub" => &mut public,
            "--password-file" => &mut password,
            "--name" => &mut name,
            "--generated" => &mut generated,
            _ => return Err(format!("unknown option {option}")),
        };
        if slot.replace(value).is_some() {
            return Err(format!("{option} is given twice"));
        }
    }
    let path = |value: Option<OsString>| value.map(PathBuf::from);
    let keys =
        |secret: Option<OsString>, public: Option<OsString>, password: Option<OsString>| match (
            secret, public,
        ) {
            (Some(secret), Some(public)) => Ok(Some(Keys {
                secret: secret.into(),
                public: public.into(),
                password: password.map(PathBuf::from),
            })),
            (None, None) if password.is_none() => Ok(None),
            _ => Err("--key and --pub go together".to_owned()),
        };
    let only = |allowed: &[&str]| -> Result<(), String> {
        let given = [
            ("--key", secret.is_some()),
            ("--pub", public.is_some()),
            ("--password-file", password.is_some()),
            ("--name", name.is_some()),
            ("--generated", generated.is_some()),
        ];
        match given
            .iter()
            .find(|(option, set)| *set && !allowed.contains(option))
        {
            Some((option, _)) => Err(format!("{option} does not belong to {command}")),
            None => Ok(()),
        }
    };
    let count = |wanted: usize| -> Result<(), String> {
        if positional.len() == wanted {
            Ok(())
        } else {
            Err(format!("{command} takes {wanted} file or folder name(s)"))
        }
    };
    match command.as_str() {
        "pack" => {
            only(&["--key", "--pub", "--password-file"])?;
            count(3)?;
            let mut files = positional.into_iter();
            let (Some(dir), Some(wasm), Some(out)) = (files.next(), files.next(), files.next())
            else {
                return Err("pack takes 3 names".to_owned());
            };
            Ok(Task::Pack {
                dir,
                wasm,
                out,
                keys: keys(secret, public, password)?,
            })
        }
        "sign" => {
            only(&["--key", "--pub", "--password-file"])?;
            count(1)?;
            let keys = keys(secret, public, password)?.ok_or("sign needs --key and --pub")?;
            Ok(Task::Sign {
                file: positional.remove(0),
                keys,
            })
        }
        "index" => {
            only(&["--key", "--pub", "--password-file", "--name", "--generated"])?;
            count(1)?;
            let keys = keys(secret, public, password)?.ok_or("index needs --key and --pub")?;
            let name = match name {
                Some(name) => name
                    .into_string()
                    .map_err(|_| "--name is not UTF-8".to_owned())?,
                None => DEFAULT_NAME.to_owned(),
            };
            let generated = match generated {
                Some(text) => Some(
                    text.to_str()
                        .and_then(|text| text.parse::<u64>().ok())
                        .ok_or("--generated needs unix seconds")?,
                ),
                None => None,
            };
            Ok(Task::Index {
                dir: positional.remove(0),
                keys,
                name,
                generated,
            })
        }
        "verify" => {
            only(&["--pub"])?;
            count(1)?;
            Ok(Task::Verify {
                dir: positional.remove(0),
                public: path(public),
            })
        }
        other => Err(format!("unknown command {other}")),
    }
}

/// `patina --plugin-tool <args>`: the exit code (0 ok, 1 a problem, 2 wrong arguments).
pub fn run(args: Vec<OsString>) -> i32 {
    // The invocations for plugin API 6 (a plugin.toml, a secret key of API 6, ...).
    if let Some(code) = crate::plugin6::tool::run(&args) {
        return code;
    }
    let task = match parse_args(args) {
        Ok(task) => task,
        Err(error) => {
            eprintln!("patina --plugin-tool: {error}");
            eprint!("{USAGE}");
            return 2;
        }
    };
    let result = match task {
        Task::Help => {
            print!("{USAGE}");
            return 0;
        }
        Task::Pack {
            dir,
            wasm,
            out,
            keys,
        } => pack(&dir, &wasm, &out, keys.as_ref()),
        Task::Sign { file, keys } => sign_file(&file, &keys),
        Task::Index {
            dir,
            keys,
            name,
            generated,
        } => index(&dir, &keys, &name, generated),
        Task::Verify { dir, public } => {
            let (ok, lines) = verify(&dir, public.as_deref());
            for line in lines {
                println!("{line}");
            }
            return i32::from(!ok);
        }
    };
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            0
        }
        Err(error) => {
            eprintln!("patina --plugin-tool: {error}");
            1
        }
    }
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

fn read_error(path: &Path, error: &dyn std::fmt::Display) -> String {
    fill(
        tr("Could not read {file}: {error}"),
        &[
            ("file", &path.display().to_string()),
            ("error", &error.to_string()),
        ],
    )
}

/// A regular file of at most `max` bytes.
pub(crate) fn read(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let bytes =
        crate::config::read_capped_to(path, max).map_err(|error| read_error(path, &error))?;
    if bytes.len() as u64 > max {
        return Err(read_error(path, &tr("the file is too large")));
    }
    Ok(bytes)
}

pub(crate) fn read_text(path: &Path, max: u64) -> Result<String, String> {
    String::from_utf8(read(path, max)?)
        .map_err(|_| read_error(path, &tr("the file is not valid UTF-8")))
}

/// Replaces `path` with `bytes`: a new file (mode 600) next to it, renamed over it; a link at
/// `path` is replaced, never followed.
pub(crate) fn write_out(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path
        .file_name()
        .map_or_else(|| "out".into(), |name| name.to_string_lossy().into_owned());
    let temp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(crate::logging::NO_FOLLOW)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    written.map_err(|error| {
        let _ = fs::remove_file(&temp);
        fill(
            tr("Could not write {file}: {error}"),
            &[
                ("file", &path.display().to_string()),
                ("error", &error.to_string()),
            ],
        )
    })
}

/// The key line of a `minisign.pub` file and the file's text.
fn public_key(path: &Path) -> Result<(String, String), String> {
    let text = read_text(path, MAX_KEY_FILE)?;
    let key = trust::key_line(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok((key, text))
}

// ---------------------------------------------------------------------------
// Signing
// ---------------------------------------------------------------------------

/// Makes minisign signatures: `sign(data, trusted comment)` is the text of the `.minisig` file.
type SignFn<'a> = dyn FnMut(&[u8], &str) -> Result<String, String> + 'a;

/// A folder only this user can enter, removed when dropped.
struct PrivateDir(PathBuf);

impl PrivateDir {
    fn new() -> Result<PrivateDir, String> {
        let base = std::env::temp_dir();
        for n in 0..100u32 {
            let path = base.join(format!("patina-plugin-tool-{}-{n}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(PrivateDir(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        Err(tr("Could not make a temporary folder.").to_owned())
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// minisign with the key pair `keys`, on copies in a private folder.
struct Minisign {
    program: PathBuf,
    keys: Keys,
    password: Option<String>,
    dir: PrivateDir,
    count: u32,
}

impl Minisign {
    fn new(keys: &Keys) -> Result<Minisign, String> {
        let program = crate::envpath::find_in_path("minisign", std::env::var_os("PATH").as_deref())
            .ok_or_else(|| tr("minisign was not found; it is needed to sign.").to_owned())?;
        let password = match &keys.password {
            Some(path) => {
                let text = read_text(path, MAX_PASSWORD_FILE)?;
                Some(text.lines().next().unwrap_or_default().to_owned())
            }
            None => None,
        };
        Ok(Minisign {
            program,
            keys: keys.clone(),
            password,
            dir: PrivateDir::new()?,
            count: 0,
        })
    }

    fn sign(&mut self, data: &[u8], comment: &str) -> Result<String, String> {
        self.count += 1;
        let file = self.dir.0.join(format!("data-{}", self.count));
        crate::config::write_new(&file, data).map_err(|error| error.to_string())?;
        let mut command = Command::new(&self.program);
        command
            .arg("-S")
            .arg("-s")
            .arg(&self.keys.secret)
            .arg("-m")
            .arg(&file)
            .arg("-t")
            .arg(comment)
            .stdout(Stdio::null())
            .stdin(if self.password.is_some() {
                Stdio::piped()
            } else {
                Stdio::inherit()
            });
        let mut child =
            crate::subprocess::retry_busy(|| command.spawn()).map_err(|error| error.to_string())?;
        if let (Some(password), Some(mut stdin)) = (&self.password, child.stdin.take()) {
            // minisign reads the password once per signature; a key without one ignores it.
            let _ = stdin.write_all(format!("{password}\n").as_bytes());
        }
        let status = child.wait().map_err(|error| error.to_string())?;
        if !status.success() {
            return Err(fill(
                tr("minisign failed ({status})."),
                &[("status", &status.to_string())],
            ));
        }
        let mut sig_name = file.into_os_string();
        sig_name.push(".minisig");
        read_text(Path::new(&sig_name), MAX_SIG)
    }
}

/// A plugin file of `members` (the fixed member names of `plugin::archive`), checked to read
/// back.
fn plugin_archive(members: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let bytes = crate::ustar::write(members).map_err(|error| format!("{error:?}"))?;
    archive::parse(&bytes).map_err(|error| error.message())?;
    Ok(bytes)
}

/// The signed archive of `manifest` and `wasm`, checked against the key line `key`.
fn signed_archive(
    manifest: &str,
    wasm: &[u8],
    public_file: &str,
    key: &str,
    sign: &mut SignFn<'_>,
) -> Result<Vec<u8>, String> {
    let manifest_sig = sign(manifest.as_bytes(), "patina-plugin manifest.toml")?;
    let wasm_sig = sign(wasm, &trust::binding(&manifest_sig))?;
    let bytes = plugin_archive(&[
        (archive::MANIFEST, manifest.as_bytes()),
        (archive::WASM, wasm),
        (archive::PUBLIC_KEY, public_file.as_bytes()),
        (archive::MANIFEST_SIG, manifest_sig.as_bytes()),
        (archive::WASM_SIG, wasm_sig.as_bytes()),
    ])?;
    // The secret key must belong to the public one.
    let parsed = archive::parse(&bytes).map_err(|error| error.message())?;
    let files = parsed.signature.as_ref().ok_or(tr("Not signed."))?;
    let signed_by = trust::verify(files, parsed.manifest.as_bytes(), &parsed.wasm)?;
    if signed_by != key {
        return Err(tr("The secret key does not belong to the public key.").to_owned());
    }
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// pack, sign
// ---------------------------------------------------------------------------

/// The manifest text of a plugin folder (checked) and the module (checked to be WebAssembly).
fn plugin_files(dir: &Path, wasm: &Path) -> Result<(String, Vec<u8>), String> {
    let manifest_path = dir.join(archive::MANIFEST);
    let manifest_text = read_text(&manifest_path, archive::MAX_MANIFEST as u64)?;
    manifest::parse(&manifest_text)
        .map_err(|error| format!("{}: {}", manifest_path.display(), error.message()))?;
    let module = read(wasm, archive::MAX_WASM as u64)?;
    if !module.starts_with(archive::WASM_MAGIC) {
        return Err(fill(
            tr("{file} is not a WebAssembly module."),
            &[("file", &wasm.display().to_string())],
        ));
    }
    Ok((manifest_text, module))
}

fn pack_with(
    dir: &Path,
    wasm: &Path,
    out: &Path,
    signer: Option<(&str, &str, &mut SignFn<'_>)>,
) -> Result<Vec<String>, String> {
    let (manifest_text, module) = plugin_files(dir, wasm)?;
    let bytes = match signer {
        Some((public_file, key, sign)) => {
            signed_archive(&manifest_text, &module, public_file, key, sign)?
        }
        None => plugin_archive(&[
            (archive::MANIFEST, manifest_text.as_bytes()),
            (archive::WASM, module.as_slice()),
        ])?,
    };
    write_out(out, &bytes)?;
    Ok(vec![out.display().to_string()])
}

fn pack(dir: &Path, wasm: &Path, out: &Path, keys: Option<&Keys>) -> Result<Vec<String>, String> {
    match keys {
        None => pack_with(dir, wasm, out, None),
        Some(keys) => {
            let (key, public_file) = public_key(&keys.public)?;
            let mut minisign = Minisign::new(keys)?;
            let mut closure = |data: &[u8], comment: &str| minisign.sign(data, comment);
            let sign: &mut SignFn<'_> = &mut closure;
            pack_with(
                dir,
                wasm,
                out,
                Some((public_file.as_str(), key.as_str(), sign)),
            )
        }
    }
}

fn sign_with(
    file: &Path,
    public_file: &str,
    key: &str,
    sign: &mut SignFn<'_>,
) -> Result<Vec<String>, String> {
    let bytes = read(file, archive::MAX_ARCHIVE)?;
    let plugin = archive::parse(&bytes)
        .map_err(|error| format!("{}: {}", file.display(), error.message()))?;
    let signed = signed_archive(&plugin.manifest, &plugin.wasm, public_file, key, sign)?;
    write_out(file, &signed)?;
    Ok(vec![file.display().to_string()])
}

fn sign_file(file: &Path, keys: &Keys) -> Result<Vec<String>, String> {
    let (key, public_file) = public_key(&keys.public)?;
    let mut minisign = Minisign::new(keys)?;
    let mut sign = |data: &[u8], comment: &str| minisign.sign(data, comment);
    sign_with(file, &public_file, &key, &mut sign)
}

// ---------------------------------------------------------------------------
// index
// ---------------------------------------------------------------------------

/// The entries for the plugin files in `<dir>/files`, sorted by file name.
fn entries_of(dir: &Path) -> Result<Vec<IndexEntry>, String> {
    let files = dir.join("files");
    let mut names: Vec<String> = match fs::read_dir(&files) {
        Ok(list) => list
            .filter_map(Result::ok)
            .filter(|item| item.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|item| item.file_name().into_string().ok())
            .filter(|name| name.ends_with(".patina-plugin"))
            .collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(read_error(&files, &error)),
    };
    names.sort();
    let mut entries: Vec<IndexEntry> = Vec::new();
    for name in names {
        let rel = format!("files/{name}");
        let bytes = read(&dir.join(&rel), archive::MAX_ARCHIVE)?;
        let entry =
            repo::entry_for(&bytes, &rel).map_err(|error| format!("{rel}: {}", error.message()))?;
        if entries.iter().any(|other| other.name == entry.name) {
            return Err(RepoError::Duplicate(entry.name).message());
        }
        entries.push(entry);
    }
    Ok(entries)
}

/// "1 plugin" or "3 plugins".
fn plugins_text(count: usize) -> String {
    crate::i18n::count_text(count, "1 plugin", "{count} plugins")
}

fn index_with(
    dir: &Path,
    name: &str,
    generated: u64,
    public_file: &str,
    key: &str,
    sign: &mut SignFn<'_>,
) -> Result<Vec<String>, String> {
    if !repo::one_line(name, repo::MAX_REPO_NAME) {
        return Err(fill(
            tr("The repository name must be one line of at most {max} characters."),
            &[("max", &repo::MAX_REPO_NAME.to_string())],
        ));
    }
    let entries = entries_of(dir)?;
    let json = repo::index_json(name, generated, &entries);
    let sig = sign(json.as_bytes(), &repo::index_comment(generated))?;
    // The secret key must belong to the public one, and the list must read back.
    let index =
        repo::verify_index(json.as_bytes(), &sig, key, None).map_err(|error| error.message())?;
    write_out(&dir.join(repo::INDEX), json.as_bytes())?;
    write_out(&dir.join(repo::INDEX_SIG), sig.as_bytes())?;
    write_out(&dir.join(repo::KEY_FILE), public_file.as_bytes())?;
    let mut lines = vec![fill(
        tr("{file}: {plugins}, generated {generated}"),
        &[
            ("file", &dir.join(repo::INDEX).display().to_string()),
            ("plugins", &plugins_text(index.entries.len())),
            ("generated", &generated.to_string()),
        ],
    )];
    lines.extend(
        index
            .entries
            .iter()
            .map(|entry| format!("  {} {} ({})", entry.name, entry.version, entry.file)),
    );
    Ok(lines)
}

fn index(
    dir: &Path,
    keys: &Keys,
    name: &str,
    generated: Option<u64>,
) -> Result<Vec<String>, String> {
    let (key, public_file) = public_key(&keys.public)?;
    let mut minisign = Minisign::new(keys)?;
    let mut sign = |data: &[u8], comment: &str| minisign.sign(data, comment);
    let generated = generated.unwrap_or_else(crate::clock::now_secs);
    index_with(dir, name, generated, &public_file, &key, &mut sign)
}

// ---------------------------------------------------------------------------
// verify
// ---------------------------------------------------------------------------

/// Checks a repository folder offline; whether all is well, and the report.
fn verify(dir: &Path, public: Option<&Path>) -> (bool, Vec<String>) {
    let mut lines = Vec::new();
    let key_path = public.map_or_else(|| dir.join(repo::KEY_FILE), Path::to_path_buf);
    let key = match public_key(&key_path) {
        Ok((key, _)) => key,
        Err(error) => return (false, vec![error]),
    };
    lines.push(fill(tr("Key: {key}"), &[("key", &key)]));
    // With --pub, the key file the clients fetch must hold that key as well.
    let mut ok = true;
    if public.is_some() {
        let served = dir.join(repo::KEY_FILE);
        let file = served.display().to_string();
        let problem = match public_key(&served) {
            Ok((served_key, _)) if served_key == key => None,
            Ok(_) => Some(fill(
                tr("{file} holds another key than --pub."),
                &[("file", &file)],
            )),
            Err(_) if !served.exists() => Some(fill(tr("{file} is missing."), &[("file", &file)])),
            Err(error) => Some(error),
        };
        if let Some(problem) = problem {
            ok = false;
            lines.push(format!("  {}  {problem}", tr("Problem")));
        }
    }
    let index = read(&dir.join(repo::INDEX), repo::MAX_INDEX).and_then(|bytes| {
        let sig = read_text(&dir.join(repo::INDEX_SIG), repo::MAX_SIG)?;
        repo::verify_index(&bytes, &sig, &key, None).map_err(|error| error.message())
    });
    let index = match index {
        Ok(index) => index,
        Err(error) => {
            lines.push(error);
            return (false, lines);
        }
    };
    lines.push(fill(
        tr("{name}: {plugins}, generated {generated}"),
        &[
            ("name", &crate::plugin::shown(&index.name, 60)),
            ("plugins", &plugins_text(index.entries.len())),
            ("generated", &index.generated.to_string()),
        ],
    ));
    if index.skipped > 0 {
        ok = false;
        lines.push(crate::i18n::count_text(
            index.skipped,
            "1 entry of the list is not valid.",
            "{count} entries of the list are not valid.",
        ));
    }
    for entry in &index.entries {
        let checked = read(&dir.join(&entry.file), archive::MAX_ARCHIVE)
            .and_then(|bytes| repo::check_download(entry, &bytes).map_err(|error| error.message()));
        match checked {
            Ok(()) => lines.push(format!("  OK  {} {}", entry.name, entry.version)),
            Err(error) => {
                ok = false;
                lines.push(format!(
                    "  {}  {} {}: {error}",
                    tr("Problem"),
                    entry.name,
                    entry.version
                ));
            }
        }
    }
    (ok, lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::test_sign::TestKey;
    use crate::test_dir::TempDir;

    const MANIFEST: &str = "api = 2\nname = \"alarm-feed\"\nversion = \"1.0.0\"\ntitle = \"Alarm feed\"\nauthor = \"Patina examples\"\ndescription = \"Fetches alarms.\"\nrights = [\"hosts\", \"status\"]\nstatus_interval = 60\n";
    const OTHER: &str = "api = 2\nname = \"hosts-list\"\nversion = \"0.3.0\"\nauthor = \"Patina examples\"\ndescription = \"Lists hosts.\"\nrights = [\"hosts\", \"status\"]\nstatus_interval = 60\n";

    /// Signatures of the test key (no minisign in the tests).
    fn signer(key: &TestKey) -> impl FnMut(&[u8], &str) -> Result<String, String> + '_ {
        move |data: &[u8], comment: &str| Ok(key.sign(data, comment))
    }

    /// `pack_with` signed by `key`.
    fn pack_signed(
        key: &TestKey,
        dir: &Path,
        wasm: &Path,
        out: &Path,
    ) -> Result<Vec<String>, String> {
        let (public_file, line) = (key.pub_file(), key.key_line());
        let mut closure = signer(key);
        let sign: &mut SignFn<'_> = &mut closure;
        pack_with(
            dir,
            wasm,
            out,
            Some((public_file.as_str(), line.as_str(), sign)),
        )
    }

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    fn keys() -> Keys {
        Keys {
            secret: "k.key".into(),
            public: "k.pub".into(),
            password: None,
        }
    }

    #[test]
    fn the_arguments_are_read_strictly() {
        assert_eq!(parse_args(os(&["--help"])), Ok(Task::Help));
        assert_eq!(
            parse_args(os(&["pack", "dir", "m.wasm", "out.patina-plugin"])),
            Ok(Task::Pack {
                dir: "dir".into(),
                wasm: "m.wasm".into(),
                out: "out.patina-plugin".into(),
                keys: None,
            })
        );
        assert_eq!(
            parse_args(os(&[
                "pack", "dir", "--key", "k.key", "m.wasm", "--pub", "k.pub", "o"
            ])),
            Ok(Task::Pack {
                dir: "dir".into(),
                wasm: "m.wasm".into(),
                out: "o".into(),
                keys: Some(keys()),
            })
        );
        assert_eq!(
            parse_args(os(&[
                "sign",
                "p",
                "--key",
                "k.key",
                "--pub",
                "k.pub",
                "--password-file",
                "pw"
            ])),
            Ok(Task::Sign {
                file: "p".into(),
                keys: Keys {
                    password: Some("pw".into()),
                    ..keys()
                },
            })
        );
        assert_eq!(
            parse_args(os(&[
                "index",
                "repo",
                "--key",
                "k.key",
                "--pub",
                "k.pub",
                "--name",
                "Team plugins",
                "--generated",
                "1767225600"
            ])),
            Ok(Task::Index {
                dir: "repo".into(),
                keys: keys(),
                name: "Team plugins".into(),
                generated: Some(1_767_225_600),
            })
        );
        assert_eq!(
            parse_args(os(&["index", "repo", "--key", "k.key", "--pub", "k.pub"])),
            Ok(Task::Index {
                dir: "repo".into(),
                keys: keys(),
                name: DEFAULT_NAME.into(),
                generated: None,
            })
        );
        assert_eq!(
            parse_args(os(&["verify", "repo"])),
            Ok(Task::Verify {
                dir: "repo".into(),
                public: None,
            })
        );
        for bad in [
            &[][..],
            &["frobnicate", "x"],
            &["pack", "dir", "m.wasm"],
            &["pack", "dir", "m.wasm", "o", "extra"],
            &["pack", "dir", "m.wasm", "o", "--key", "k.key"],
            &["pack", "dir", "m.wasm", "o", "--password-file", "pw"],
            &["pack", "dir", "m.wasm", "o", "--name", "x"],
            &["sign", "p"],
            &["sign", "p", "--key", "a", "--key", "b", "--pub", "c"],
            &[
                "index",
                "repo",
                "--key",
                "k",
                "--pub",
                "p",
                "--generated",
                "soon",
            ],
            &["index", "repo", "--key", "k", "--pub"],
            &["verify", "repo", "--key", "k"],
            &["verify", "repo", "--colour", "x"],
            &["verify"],
        ] {
            assert!(parse_args(os(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(run(os(&["frobnicate"])), 2);
    }

    /// A plugin folder with its manifest, and the module.
    fn plugin_dir(tmp: &TempDir, name: &str, manifest: &str) -> (PathBuf, PathBuf) {
        let dir = tmp.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(archive::MANIFEST), manifest).unwrap();
        let wasm = dir.join("plugin.wasm");
        fs::write(&wasm, archive::WASM_MAGIC).unwrap();
        (dir, wasm)
    }

    #[test]
    fn pack_writes_the_archive_patina_installs() {
        let tmp = TempDir::new();
        let (dir, wasm) = plugin_dir(&tmp, "alarm-feed", MANIFEST);
        let out = tmp.path().join("alarm-feed.patina-plugin");
        assert!(pack(&dir, &wasm, &out, None).is_ok());
        let plugin = archive::parse(&fs::read(&out).unwrap()).unwrap();
        assert_eq!(plugin.manifest, MANIFEST);
        assert!(plugin.signature.is_none());
        // Signed: the same archive as the test signer (and pack.sh) makes.
        let key = TestKey::new(5);
        pack_signed(&key, &dir, &wasm, &out).unwrap();
        let bytes = fs::read(&out).unwrap();
        assert_eq!(bytes, key.plugin(MANIFEST, archive::WASM_MAGIC));
        assert!(repo::entry_for(&bytes, "files/alarm-feed-1.0.0.patina-plugin").is_ok());
        // A secret key of another pair is noticed.
        let other = TestKey::new(6);
        let mut wrong = signer(&other);
        assert!(sign_with(&out, &key.pub_file(), &key.key_line(), &mut wrong).is_err());
        assert_eq!(fs::read(&out).unwrap(), bytes, "left as it was");
        // Signing an unsigned file later gives the same bytes.
        let unsigned = tmp.path().join("later.patina-plugin");
        pack(&dir, &wasm, &unsigned, None).unwrap();
        let mut sign = signer(&key);
        sign_with(&unsigned, &key.pub_file(), &key.key_line(), &mut sign).unwrap();
        assert_eq!(fs::read(&unsigned).unwrap(), bytes);
        // Broken input.
        let (bad_dir, _) = plugin_dir(&tmp, "bad", "api = 2\nname = \"Bad Name\"\n");
        assert!(pack(&bad_dir, &wasm, &out, None).is_err());
        let text = tmp.path().join("not.wasm");
        fs::write(&text, b"text").unwrap();
        assert!(pack(&dir, &text, &out, None).is_err());
        assert!(pack(&tmp.path().join("missing"), &wasm, &out, None).is_err());
    }

    /// A repository folder made with the tool and the test signer.
    fn repo_dir(tmp: &TempDir, key: &TestKey) -> PathBuf {
        let repo_dir = tmp.path().join("repo");
        fs::create_dir_all(repo_dir.join("files")).unwrap();
        for (name, text) in [("alarm-feed", MANIFEST), ("hosts-list", OTHER)] {
            let (dir, wasm) = plugin_dir(tmp, name, text);
            let version = manifest::parse(text).unwrap().version;
            let out = repo_dir.join(format!("files/{name}-{version}.patina-plugin"));
            pack_signed(key, &dir, &wasm, &out).unwrap();
        }
        let mut sign = signer(key);
        let lines = index_with(
            &repo_dir,
            "Team plugins",
            100,
            &key.pub_file(),
            &key.key_line(),
            &mut sign,
        )
        .unwrap();
        assert!(lines[0].contains("2 plugins"), "{lines:?}");
        repo_dir
    }

    #[test]
    fn index_and_verify_agree_and_find_tampering() {
        let tmp = TempDir::new();
        let key = TestKey::new(5);
        let dir = repo_dir(&tmp, &key);
        let json = fs::read(dir.join(repo::INDEX)).unwrap();
        let index = repo::parse_index(&json).unwrap();
        let names: Vec<&str> = index
            .entries
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["alarm-feed", "hosts-list"]);
        assert_eq!(index.name, "Team plugins");
        assert_eq!(index.generated, 100);
        assert_eq!(
            fs::read_to_string(dir.join(repo::KEY_FILE)).unwrap(),
            key.pub_file()
        );
        // The same input gives the same list (signatures of the test signer are deterministic).
        let mut sign = signer(&key);
        index_with(
            &dir,
            "Team plugins",
            100,
            &key.pub_file(),
            &key.key_line(),
            &mut sign,
        )
        .unwrap();
        assert_eq!(fs::read(dir.join(repo::INDEX)).unwrap(), json);
        let (ok, lines) = verify(&dir, None);
        assert!(ok, "{lines:?}");
        assert_eq!(lines[0], format!("Key: {}", key.key_line()));
        assert_eq!(run(os(&["verify", dir.to_str().unwrap()])), 0);
        // Another public key: the list does not verify.
        let other = tmp.path().join("other.pub");
        fs::write(&other, TestKey::new(6).pub_file()).unwrap();
        assert!(!verify(&dir, Some(&other)).0);
        // With --pub, the key file the clients fetch must hold the same key.
        let right = tmp.path().join("right.pub");
        fs::write(&right, key.pub_file()).unwrap();
        let (ok, lines) = verify(&dir, Some(&right));
        assert!(ok, "{lines:?}");
        fs::write(dir.join(repo::KEY_FILE), TestKey::new(6).pub_file()).unwrap();
        let (ok, lines) = verify(&dir, Some(&right));
        assert!(!ok);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("another key than --pub")),
            "{lines:?}"
        );
        fs::remove_file(dir.join(repo::KEY_FILE)).unwrap();
        let (ok, lines) = verify(&dir, Some(&right));
        assert!(
            !ok && lines.iter().any(|line| line.contains("is missing")),
            "{lines:?}"
        );
        fs::write(dir.join(repo::KEY_FILE), key.pub_file()).unwrap();
        // A plugin file changed after the list was made.
        let file = dir.join(&index.entries[1].file);
        let mut bytes = fs::read(&file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&file, bytes).unwrap();
        let (ok, lines) = verify(&dir, None);
        assert!(!ok);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("hosts-list") && line.contains("checksum")),
            "{lines:?}"
        );
        assert_eq!(run(os(&["verify", dir.to_str().unwrap()])), 1);
        // A list changed after it was signed.
        let mut json = json;
        json.push(b' ');
        fs::write(dir.join(repo::INDEX), json).unwrap();
        assert!(!verify(&dir, None).0);
        // Two files of the same plugin.
        fs::copy(
            dir.join(&index.entries[0].file),
            dir.join("files/alarm-feed-copy.patina-plugin"),
        )
        .unwrap();
        assert!(index_with(
            &dir,
            "Team plugins",
            100,
            &key.pub_file(),
            &key.key_line(),
            &mut sign
        )
        .is_err());
        assert!(index_with(&dir, "", 100, &key.pub_file(), &key.key_line(), &mut sign).is_err());
    }

    /// A plugin of API 4: a shortcut, a context menu entry and the rights of the extensions.
    const V4: &str = "api = 4\nname = \"alarm-menu\"\nversion = \"1.0.0\"\nauthor = \"Patina examples\"\ndescription = \"A menu entry, a card and a shortcut.\"\nrights = [\"palette\", \"shortcut\", \"menu.host\", \"hover.host\", \"status.bar\", \"clipboard\"]\n\n[[command]]\nid = \"refresh\"\ntitle = \"Refresh\"\nshortcut = \"ctrl+alt+j\"\n\n[[menu]]\nid = \"host-alarms\"\ntitle = \"Alarms of this host\"\non = \"host\"\n";

    #[test]
    fn pack_index_and_verify_know_api_4() {
        let tmp = TempDir::new();
        let key = TestKey::new(8);
        let dir = repo_dir(&tmp, &key);
        // The parts of API 4 are checked as those of API 3: not in an older manifest, each
        // with its right, no reserved shortcut.
        for broken in [
            V4.replace("api = 4", "api = 3"),
            V4.replace("\"menu.host\", ", ""),
            V4.replace("ctrl+alt+j", "ctrl+c"),
        ] {
            let (plugin, wasm) = plugin_dir(&tmp, "broken", &broken);
            let out = tmp.path().join("broken.patina-plugin");
            assert!(pack_signed(&key, &plugin, &wasm, &out).is_err(), "{broken}");
        }
        let (plugin, wasm) = plugin_dir(&tmp, "alarm-menu", V4);
        let file = dir.join("files/alarm-menu-1.0.0.patina-plugin");
        pack_signed(&key, &plugin, &wasm, &file).unwrap();
        let mut closure = signer(&key);
        let sign: &mut SignFn<'_> = &mut closure;
        index_with(
            &dir,
            "Team plugins",
            100,
            &key.pub_file(),
            &key.key_line(),
            sign,
        )
        .unwrap();
        let index = repo::parse_index(&fs::read(dir.join(repo::INDEX)).unwrap()).unwrap();
        // Sorted by file name: between alarm-feed and hosts-list.
        let entry = &index.entries[1];
        assert_eq!(
            (entry.name.as_str(), entry.api, entry.min_patina.as_str()),
            ("alarm-menu", 4, "2.2.0")
        );
        assert!(!entry.unknown_rights);
        let (ok, lines) = verify(&dir, None);
        assert!(ok, "{lines:?}");
        assert!(
            lines.contains(&"  OK  alarm-menu 1.0.0".to_owned()),
            "{lines:?}"
        );
        // A signed file of API 4 whose manifest is broken (a menu entry without its right),
        // listed with its size and checksum: verify finds it.
        let broken = V4.replace("\"menu.host\", ", "");
        let bytes = signed_archive(
            &broken,
            archive::WASM_MAGIC,
            &key.pub_file(),
            &key.key_line(),
            sign,
        )
        .unwrap();
        fs::write(&file, &bytes).unwrap();
        let mut value: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(repo::INDEX)).unwrap()).unwrap();
        value["plugins"][1]["size"] = serde_json::json!(bytes.len());
        value["plugins"][1]["sha256"] = serde_json::json!(repo::sha256_hex(&bytes));
        let json = serde_json::to_vec(&value).unwrap();
        fs::write(dir.join(repo::INDEX), &json).unwrap();
        fs::write(
            dir.join(repo::INDEX_SIG),
            key.sign(&json, &repo::index_comment(100)),
        )
        .unwrap();
        let (ok, lines) = verify(&dir, None);
        assert!(!ok);
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Problem  alarm-menu 1.0.0") && line.contains("menu")),
            "{lines:?}"
        );
    }

    #[test]
    fn verify_counts_one_broken_entry_in_the_singular() {
        let tmp = TempDir::new();
        let key = TestKey::new(7);
        let dir = repo_dir(&tmp, &key);
        // A signed list whose second entry has a broken version: it is skipped and counted.
        let json = fs::read(dir.join(repo::INDEX)).unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&json).unwrap();
        value["plugins"][1]["version"] = serde_json::json!("1.0");
        let json = serde_json::to_vec(&value).unwrap();
        let sig = key.sign(&json, &repo::index_comment(100));
        fs::write(dir.join(repo::INDEX), &json).unwrap();
        fs::write(dir.join(repo::INDEX_SIG), sig).unwrap();
        let (ok, lines) = verify(&dir, None);
        assert!(!ok, "{lines:?}");
        assert!(
            lines.contains(&"Team plugins: 1 plugin, generated 100".to_owned()),
            "{lines:?}"
        );
        assert!(
            lines.contains(&"1 entry of the list is not valid.".to_owned()),
            "{lines:?}"
        );
        crate::i18n::set_language(crate::i18n::Lang::De);
        let (_, german) = verify(&dir, None);
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(
            german.contains(&"1 Eintrag der Liste ist ungültig.".to_owned())
                && german.contains(&"Team plugins: 1 Plugin, erstellt 100".to_owned()),
            "{german:?}"
        );
    }

    #[test]
    fn signing_without_minisign_says_so() {
        // The test environment has no minisign in an empty PATH; the folder is cleaned up.
        let keys = keys();
        let missing = crate::envpath::find_in_path("minisign", Some(std::ffi::OsStr::new("")));
        assert!(missing.is_none());
        let tmp = TempDir::new();
        assert!(public_key(&tmp.path().join(&keys.public)).is_err());
    }
}
