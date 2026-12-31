// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina --plugin-tool` for API 7: keys, packages and repositories, offline, with the same
//! rules Patina applies when it installs. Never touches the installed plugins, never uses the
//! network, never runs the plugin.
//!
//! ```text
//! keygen <prefix>                          <prefix>.key (secret, mode 600) and <prefix>.pub
//! fingerprint <file.pub | file.patina-plugin>
//! pack <plugin-dir> <out.patina-plugin> [--key <k.key>] [--component <file.wasm>]
//! sign <file.patina-plugin> --key <k.key>  (replaces the signature)
//! index <repo-dir> --key <repo.key> [--name <text>] [--generated <unix seconds>]
//! verify <file.patina-plugin | repo-dir> [--fingerprint <hex>]
//! ```

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::archive::{self, Package};
use super::manifest::{self, Entry, Manifest};
use super::repo;
use super::sign::{self, SigningKey};
use super::{component, MANIFEST};
use crate::i18n::{fill, tr};

pub const USAGE: &str = "\
Usage: patina --plugin-tool keygen <prefix>
       patina --plugin-tool fingerprint <file.pub | file.patina-plugin>
       patina --plugin-tool pack <plugin-dir> <out.patina-plugin> [--key <k.key>] [--component <file.wasm>]
       patina --plugin-tool sign <file.patina-plugin> --key <k.key>
       patina --plugin-tool index <repo-dir> --key <repo.key> [--name <text>] [--generated <unix seconds>]
       patina --plugin-tool verify <file.patina-plugin | repo-dir> [--fingerprint <hex>]

  keygen       make a signing key (Ed25519 + ML-DSA-87): <prefix>.key stays secret, <prefix>.pub is public
  fingerprint  the fingerprint of a public key or of the signer of a package
  pack         make a package of plugin.toml and the files it names (signed with --key)
  sign         sign a package (replaces its signature)
  index        write index.json for <repo-dir>/files/*.patina-plugin, sign it, copy the public key
  verify       check a package (signature, hashes, manifest, component imports, scripts) or a
               repository folder offline
";

/// A package or key path is at most this long in the output.
const FILES: &str = "files";

#[derive(Debug, Default)]
struct Opts {
    positional: Vec<PathBuf>,
    key: Option<PathBuf>,
    component: Option<PathBuf>,
    name: Option<String>,
    generated: Option<u64>,
    fingerprint: Option<String>,
}

fn parse(args: &[OsString]) -> Result<(String, Opts), String> {
    let mut it = args.iter();
    let command = it
        .next()
        .and_then(|c| c.to_str())
        .ok_or("a command is missing")?
        .to_owned();
    let mut o = Opts::default();
    while let Some(arg) = it.next() {
        let Some(option) = arg.to_str().filter(|a| a.starts_with("--")) else {
            o.positional.push(PathBuf::from(arg));
            continue;
        };
        let value = it.next().ok_or_else(|| format!("{option} needs a value"))?;
        let text = || {
            value
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("{option} is not UTF-8"))
        };
        let twice = |set: bool| {
            if set {
                Err(format!("{option} is given twice"))
            } else {
                Ok(())
            }
        };
        match option {
            "--key" => {
                twice(o.key.is_some())?;
                o.key = Some(value.into());
            }
            "--component" => {
                twice(o.component.is_some())?;
                o.component = Some(value.into());
            }
            "--name" => {
                twice(o.name.is_some())?;
                o.name = Some(text()?);
            }
            "--generated" => {
                twice(o.generated.is_some())?;
                o.generated = Some(
                    text()?
                        .parse()
                        .map_err(|_| "--generated needs unix seconds".to_owned())?,
                );
            }
            "--fingerprint" => {
                twice(o.fingerprint.is_some())?;
                o.fingerprint = Some(text()?);
            }
            _ => return Err(format!("unknown option {option}")),
        }
    }
    Ok((command, o))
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
fn read(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let bytes =
        crate::config::read_capped_to(path, max).map_err(|error| read_error(path, &error))?;
    if bytes.len() as u64 > max {
        return Err(read_error(path, &tr("the file is too large")));
    }
    Ok(bytes)
}

fn read_text(path: &Path, max: u64) -> Result<String, String> {
    String::from_utf8(read(path, max)?)
        .map_err(|_| read_error(path, &tr("the file is not valid UTF-8")))
}

/// Writes `bytes` to a new file next to `path` (mode 600, no link followed) and renames it.
fn write_out(path: &Path, bytes: &[u8]) -> Result<(), String> {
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
        io::Write::write_all(&mut file, bytes)?;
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

/// Whether the first argument asks for the help (`patina --help` points to `--plugin-tool --help`).
fn wants_help(args: &[OsString]) -> bool {
    args.first()
        .is_some_and(|c| c == "help" || c == "--help" || c == "-h")
}

/// `patina --plugin-tool <args>`: the exit code.
pub fn run(args: &[OsString]) -> i32 {
    if wants_help(args) {
        print!("{USAGE}");
        return 0;
    }
    let result = parse(args).and_then(|(command, o)| match command.as_str() {
        "keygen" => keygen(&o),
        "fingerprint" => fingerprint(&o),
        "pack" => pack(&o),
        "sign" => sign_file(&o),
        "index" => index(&o),
        "verify" => verify(&o),
        _ => Err(format!("unknown command {command}")),
    });
    match result {
        Ok((ok, lines)) => {
            for line in lines {
                println!("{line}");
            }
            i32::from(!ok)
        }
        Err(error) => {
            eprintln!("patina --plugin-tool: {error}");
            eprint!("{USAGE}");
            2
        }
    }
}

type Report = Result<(bool, Vec<String>), String>;

fn one<'a>(o: &'a Opts, what: &str) -> Result<&'a Path, String> {
    match o.positional.as_slice() {
        [one] => Ok(one),
        _ => Err(format!("{what} takes one file or folder name")),
    }
}

fn secret_key(path: &Path) -> Result<SigningKey, String> {
    let text = read_text(path, sign::MAX_SECRET_FILE as u64)?;
    sign::read_secret(&text).map_err(|e| format!("{}: {e}", path.display()))
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// A new file (mode 600), never an existing one.
fn create_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(crate::logging::NO_FOLLOW)
        .open(path)
        .map_err(|e| format!("could not create {}: {e}", path.display()))?;
    // Only a file made here is removed again; an existing key is never touched.
    io::Write::write_all(&mut file, bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| {
            let _ = fs::remove_file(path);
            format!("could not write {}: {e}", path.display())
        })
}

fn keygen(o: &Opts) -> Report {
    let prefix = one(o, "keygen")?;
    let (secret, public) = (with_ext(prefix, "key"), with_ext(prefix, "pub"));
    let key = SigningKey::generate().map_err(|e| e.to_string())?;
    create_new(&secret, sign::secret_file(&key).as_bytes())?;
    if let Err(e) = create_new(&public, sign::public_file(&key.verifying_key()).as_bytes()) {
        let _ = fs::remove_file(&secret);
        return Err(e);
    }
    let fp = sign::fingerprint(&key.verifying_key());
    Ok((
        true,
        vec![
            format!("secret key (keep it private): {}", secret.display()),
            format!("public key: {}", public.display()),
            format!("fingerprint: {}", sign::fingerprint_spaced(&fp)),
        ],
    ))
}

fn with_ext(prefix: &Path, ext: &str) -> PathBuf {
    let mut name = prefix.as_os_str().to_owned();
    name.push(".");
    name.push(ext);
    PathBuf::from(name)
}

fn fingerprint(o: &Opts) -> Report {
    let path = one(o, "fingerprint")?;
    let bytes = read(path, archive::MAX_ARCHIVE)?;
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(sign::MAX_PUBLIC_FILE)]);
    if text.starts_with("patina-7 public-key") {
        let key = sign::read_public(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        return Ok((
            true,
            vec![sign::fingerprint_spaced(&sign::fingerprint(&key))],
        ));
    }
    let package = archive::open(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    match package.signer {
        Some(fp) => Ok((true, vec![sign::fingerprint_spaced(&fp)])),
        None => Ok((false, vec![format!("{} is not signed", path.display())])),
    }
}

// ---------------------------------------------------------------------------
// Packages
// ---------------------------------------------------------------------------

/// A regular file (never a link) of the package folder, within the limit of its kind.
fn read_member(path: &Path, name: &str) -> Result<Vec<u8>, String> {
    let max = archive::member_limit(name)
        .ok_or_else(|| format!("{name} is not a file a package may hold"))?;
    let meta = fs::symlink_metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "{} is not a regular file (links are not followed)",
            path.display()
        ));
    }
    read(path, max as u64)
}

fn pack(o: &Opts) -> Report {
    let [dir, out] = o.positional.as_slice() else {
        return Err("pack takes a plugin folder and the file to write".to_owned());
    };
    let text = read_text(&dir.join(MANIFEST), manifest::MAX_MANIFEST as u64)?;
    let m = manifest::parse(&text).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut files = BTreeMap::new();
    for name in m.files() {
        let path = match (&o.component, &m.entry) {
            (Some(own), Entry::Component(entry)) if *entry == name => own.clone(),
            _ => dir.join(&name),
        };
        files.insert(name.clone(), read_member(&path, &name)?);
    }
    let key = o.key.as_deref().map(secret_key).transpose()?;
    let package = archive::pack(&text, files, key.as_ref()).map_err(|e| e.to_string())?;
    // A package that does not pass the check is not written.
    let report = check_package(&package);
    if !report.problems.is_empty() {
        return Ok((
            false,
            report
                .problems
                .iter()
                .map(|p| format!("Problem  {p}"))
                .collect(),
        ));
    }
    let bytes = package.to_bytes().map_err(|e| e.to_string())?;
    write_out(out, &bytes)?;
    let mut lines = vec![format!("{} ({} bytes)", out.display(), bytes.len())];
    lines.extend(report.facts);
    Ok((true, lines))
}

fn sign_file(o: &Opts) -> Report {
    let file = one(o, "sign")?;
    let key = secret_key(o.key.as_deref().ok_or("sign needs --key")?)?;
    let package = archive::open(&read(file, archive::MAX_ARCHIVE)?)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let signed = archive::pack(&package.manifest_text, package.files, Some(&key))
        .map_err(|e| e.to_string())?;
    write_out(file, &signed.to_bytes().map_err(|e| e.to_string())?)?;
    Ok((
        true,
        vec![format!(
            "{}: signed by {}",
            file.display(),
            spaced(signed.signer.as_deref())
        )],
    ))
}

fn spaced(fp: Option<&str>) -> String {
    fp.map_or_else(|| "nobody".to_owned(), sign::fingerprint_spaced)
}

/// What `verify` found in a package.
#[derive(Debug, Default)]
pub struct Checked {
    pub facts: Vec<String>,
    pub problems: Vec<String>,
}

/// The checks beyond the package format: the component against its rights, the scripts, the
/// message ids the manifest names.
pub fn check_package(p: &Package) -> Checked {
    let m = &p.manifest;
    let mut c = Checked::default();
    c.facts.push(format!("{} {}: {}", m.id, m.version, m.name));
    c.facts.push(match &p.signer {
        Some(fp) => format!("signed by {}", sign::fingerprint_spaced(fp)),
        None => "not signed".to_owned(),
    });
    c.facts.push(format!(
        "rights: {}",
        if m.rights.is_empty() {
            "none".to_owned()
        } else {
            m.rights
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    ));
    match &m.entry {
        Entry::Component(name) => {
            if let Err(e) = component::check(&p.files[name], m) {
                c.problems.push(format!("{name}: {e}"));
            }
        }
        Entry::Script(main) => {
            for name in std::iter::once(main).chain(&m.modules) {
                if let Err(e) = component::lua_precheck(name, &p.files[name]) {
                    c.problems.push(e);
                }
            }
        }
    }
    c.problems.extend(missing_messages(m, &p.files));
    c
}

/// The ids of messages that plugin.toml names (settings pages) and l10n/en.ftl lacks.
fn missing_messages(m: &Manifest, files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let Some(en) = files
        .get("l10n/en.ftl")
        .and_then(|b| std::str::from_utf8(b).ok())
    else {
        return Vec::new();
    };
    let defined: std::collections::BTreeSet<&str> = en
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(id, _)| id.trim())
        .filter(|id| manifest::valid_msg_id(id))
        .collect();
    let mut named: Vec<&str> = Vec::new();
    for s in &m.settings {
        named.push(&s.title);
        for i in &s.items {
            named.push(&i.title);
            named.extend(i.help.as_deref());
            if let manifest::SettingKind::Choice(list) = &i.kind {
                named.extend(list.iter().map(|(_, label, _)| label.as_str()));
            }
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    named
        .into_iter()
        .filter(|id| !defined.contains(id) && seen.insert(*id))
        .map(|id| format!("l10n/en.ftl has no message \"{id}\", which plugin.toml names"))
        .collect()
}

// ---------------------------------------------------------------------------
// Repositories
// ---------------------------------------------------------------------------

fn package_files(dir: &Path) -> Result<Vec<String>, String> {
    let files = dir.join(FILES);
    let mut names: Vec<String> = match fs::read_dir(&files) {
        Ok(list) => list
            .filter_map(Result::ok)
            .filter(|item| item.file_type().is_ok_and(|kind| kind.is_file()))
            .filter_map(|item| item.file_name().into_string().ok())
            .filter(|name| name.ends_with(".patina-plugin"))
            .collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", files.display())),
    };
    names.sort();
    Ok(names.into_iter().map(|n| format!("{FILES}/{n}")).collect())
}

fn index(o: &Opts) -> Report {
    let dir = one(o, "index")?;
    let key = secret_key(o.key.as_deref().ok_or("index needs --key")?)?;
    let name = o.name.clone().unwrap_or_else(|| "Plugins".to_owned());
    if !super::repo::one_line(&name, repo::MAX_REPO_NAME) {
        return Err(format!(
            "the repository name must be one line of at most {} characters",
            repo::MAX_REPO_NAME
        ));
    }
    let generated = o.generated.unwrap_or_else(crate::clock::now_secs);
    let mut entries: Vec<repo::IndexEntry> = Vec::new();
    for rel in package_files(dir)? {
        let bytes = read(&dir.join(&rel), archive::MAX_ARCHIVE)?;
        let entry = repo::entry_for(&bytes, &rel).map_err(|e| format!("{rel}: {e}"))?;
        // What is listed passes the same checks as a package on its own.
        let package = archive::open(&bytes).map_err(|e| format!("{rel}: {e}"))?;
        if let Some(problem) = check_package(&package).problems.first() {
            return Err(format!("{rel}: {problem}"));
        }
        if entries.iter().any(|e| e.id == entry.id) {
            return Err(format!(
                "{rel}: the plugin {} is in the folder twice",
                entry.id
            ));
        }
        entries.push(entry);
    }
    let json = repo::index_json(&name, generated, &entries);
    let sig = sign::sign(&key, sign::CONTEXT_INDEX, json.as_bytes()).map_err(|e| e.to_string())?;
    let public = sign::public_file(&key.verifying_key());
    // The list must read back and verify with the key written next to it.
    let fp = sign::fingerprint(&key.verifying_key());
    let index =
        repo::verify_index(json.as_bytes(), &sig, &public, &fp, None).map_err(|e| e.to_string())?;
    write_out(&dir.join(repo::INDEX), json.as_bytes())?;
    write_out(&dir.join(repo::INDEX_SIG), sig.as_bytes())?;
    write_out(&dir.join(repo::KEY_FILE), public.as_bytes())?;
    let mut lines = vec![
        format!(
            "{}: {} plugin(s), generated {generated}",
            dir.join(repo::INDEX).display(),
            index.entries.len()
        ),
        format!(
            "repository key fingerprint (for those who add it): {}",
            sign::fingerprint_spaced(&fp)
        ),
    ];
    lines.extend(
        index
            .entries
            .iter()
            .map(|e| format!("  {} {} ({})", e.id, e.version, e.file)),
    );
    Ok((true, lines))
}

fn verify(o: &Opts) -> Report {
    let path = one(o, "verify")?;
    if path.is_dir() {
        verify_repo(path, o.fingerprint.as_deref())
    } else {
        verify_package_file(path)
    }
}

fn verify_package_file(path: &Path) -> Report {
    let bytes = read(path, archive::MAX_ARCHIVE)?;
    match archive::open(&bytes) {
        Err(e) => Ok((false, vec![format!("Problem  {e}")])),
        Ok(p) => {
            let c = check_package(&p);
            let mut lines = c.facts;
            lines.extend(c.problems.iter().map(|p| format!("Problem  {p}")));
            Ok((c.problems.is_empty(), lines))
        }
    }
}

fn verify_repo(dir: &Path, fingerprint: Option<&str>) -> Report {
    let key_text = read_text(&dir.join(repo::KEY_FILE), sign::MAX_PUBLIC_FILE as u64)?;
    let key = sign::read_public(&key_text).map_err(|e| format!("{}: {e}", repo::KEY_FILE))?;
    let fp = sign::fingerprint(&key);
    let mut lines = vec![format!("repository key: {}", sign::fingerprint_spaced(&fp))];
    let mut ok = true;
    // Without --fingerprint the key is checked against itself: the signature, not who signed.
    let pinned = fingerprint.map_or_else(|| fp.clone(), |f| f.replace(' ', "").to_lowercase());
    let index_bytes = read(&dir.join(repo::INDEX), super::repo::MAX_INDEX)?;
    let sig = read_text(&dir.join(repo::INDEX_SIG), sign::MAX_SIGNATURE_FILE as u64)?;
    let index = match repo::verify_index(&index_bytes, &sig, &key_text, &pinned, None) {
        Ok(index) => index,
        Err(e) => {
            lines.push(format!("Problem  {e}"));
            return Ok((false, lines));
        }
    };
    lines.push(format!(
        "{}: {} plugin(s), generated {}",
        index.name,
        index.entries.len(),
        index.generated
    ));
    let listed: Vec<&str> = index.entries.iter().map(|e| e.file.as_str()).collect();
    for rel in package_files(dir)? {
        if !listed.contains(&rel.as_str()) {
            ok = false;
            lines.push(format!(
                "Problem  {rel} is in the folder but not in the list"
            ));
        }
    }
    for entry in &index.entries {
        let checked = read(&dir.join(&entry.file), archive::MAX_ARCHIVE)
            .and_then(|bytes| repo::check_download(entry, &bytes).map_err(|e| e.to_string()))
            .and_then(|package| {
                check_package(&package)
                    .problems
                    .into_iter()
                    .next()
                    .map_or(Ok(()), Err)
            });
        match checked {
            Ok(()) => lines.push(format!("  OK  {} {}", entry.id, entry.version)),
            Err(e) => {
                ok = false;
                lines.push(format!("  Problem  {} {}: {e}", entry.id, entry.version));
            }
        }
    }
    Ok((ok, lines))
}

#[cfg(test)]
mod tests;
