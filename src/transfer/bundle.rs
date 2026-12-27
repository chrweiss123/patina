// SPDX-License-Identifier: GPL-3.0-or-later
//! The export file (`.patina-export`): a plain ustar archive (see `ustar.rs`, `tar tf` lists it)
//! whose first member describes it, followed by the native files of the exported areas:
//!
//! | member | content |
//! |--------|---------|
//! | `patina-export.toml` | `format`, `patina` (the version that wrote it), `created` (Unix seconds), `areas` |
//! | `config.toml`, `snippets.toml`, `rules.toml`, `layouts.toml`, `hosts.toml`, `broadcast-selections.json`, `tunnels.toml` | the file of that area (see `AREAS`) |
//! | `themes/<stem>.toml` | a color scheme file |
//! | `plugins/<name>.patina-plugin` | a plugin archive |
//! | `plugins/<name>.grants.toml` | the rights the other device granted that plugin (a suggestion only) |
//!
//! Nothing else is read: no other names, no folders, links or paths, every member at most the
//! size of its own file type, the whole file at most `MAX_EXPORT_BYTES`. Members are checked to
//! be text here; each is read later by the parser of the file it stands for. Reading never panics
//! (fuzz target `export_file`). A newer kind of content needs a higher `format`.

use std::collections::{BTreeMap, BTreeSet};

use super::{Area, AREAS};
use crate::config::{parse_line, scan_array, Line, Value};
use crate::i18n::{fill, tr};
use crate::ustar::{self, TarError};

pub const EXTENSION: &str = "patina-export";
/// The newest format this version reads: 2 since the rules (0.11), 3 since the SSH tunnels (0.12),
/// 4 since the workspaces (2.0). An export without them is still written in the older format (see
/// [`format_for`]), so older versions can read it.
pub const FORMAT: i64 = 5;
/// The largest export file.
pub const MAX_EXPORT_BYTES: u64 = 64 << 20;
/// Most members: the description, the one-file areas, 32 color schemes, 32 plugins with their
/// rights, and room for a few more areas.
pub const MAX_MEMBERS: usize = 110;
/// The first member.
pub const META: &str = "patina-export.toml";
const MAX_META: usize = 4096;
/// A plugin's rights file (the limit of an installed plugin's `grants.toml`).
const MAX_GRANTS: usize = 16 << 10;
/// Longest version text shown from the file (a longer one is cut and ends in "…").
const MAX_VERSION_CHARS: usize = 20;
const THEMES: &str = "themes/";
const PLUGINS: &str = "plugins/";
const ARCHIVE_SUFFIX: &str = ".patina-plugin";
const GRANTS_SUFFIX: &str = ".grants.toml";

// What can be wrong with the content (English, translated when shown).
const BAD_DESCRIPTION: &str = "its description is not valid";
const AREAS_DIFFER: &str = "the list of areas does not match the content";
const ORPHAN_GRANTS: &str = "plugin rights without the plugin";
const TOO_MANY_THEMES: &str = "too many color schemes";
const TOO_MANY_PLUGINS: &str = "too many plugins";
const NAME_TWICE: &str = "a name is used twice";
const BAD_NAME: &str = "a name is not valid";
const BAD_HEADER: &str = "a header is broken";

/// The first member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub format: i64,
    /// The version of the Patina that wrote the file (printable, at most 20 characters).
    pub patina: String,
    /// Unix seconds.
    pub created: u64,
    pub areas: BTreeSet<Area>,
}

/// An exported plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEntry {
    pub name: String,
    /// The plugin archive (`.patina-plugin`), not checked here.
    pub archive: Vec<u8>,
    /// Its `grants.toml` on the other device; `None`: no rights suggested.
    pub grants: Option<String>,
}

/// The content of an export file: each member UTF-8 checked (archives excepted), not yet read
/// by its own parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle {
    pub meta: Meta,
    /// The text of each area that is one file (see `AREAS`).
    pub texts: BTreeMap<Area, String>,
    /// Color scheme files: stem and text, in file order.
    pub themes: Vec<(String, String)>,
    pub plugins: Vec<PluginEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BundleError {
    /// Not an export file at all.
    NotExport,
    /// Made by a newer Patina (its format number).
    Newer(i64),
    /// The archive is broken or holds a member it must not.
    Tar(TarError),
    /// The content does not fit together (what, in English).
    Damaged(&'static str),
    /// A member that should be text is not (its name).
    NotText(String),
    TooLarge,
}

impl BundleError {
    /// The text for the user (translated).
    pub fn message(&self) -> String {
        let damaged = |what: &'static str| {
            fill(
                tr("The export file is damaged ({what})."),
                &[("what", tr(what))],
            )
        };
        match self {
            BundleError::NotExport | BundleError::Tar(TarError::NotTar) => {
                tr("This is not a Patina export file.").to_owned()
            }
            BundleError::Newer(format) => fill(
                tr("This file was made by a newer Patina (format {n}); update Patina to import it."),
                &[("n", &format.to_string())],
            ),
            BundleError::TooLarge | BundleError::Tar(TarError::TooLarge | TarError::TooMany) => {
                tr("The export file is too large.").to_owned()
            }
            BundleError::Tar(TarError::Member(name)) => fill(
                tr("The export file contains “{name}”, which is not allowed."),
                &[("name", name)],
            ),
            BundleError::Tar(TarError::Duplicate(name)) => fill(
                tr("The export file contains “{name}” twice."),
                &[("name", name)],
            ),
            BundleError::Tar(TarError::BadHeader | TarError::Checksum) => damaged(BAD_HEADER),
            BundleError::Damaged(what) => damaged(what),
            BundleError::NotText(name) => fill(
                tr("“{name}” in the export file is not text."),
                &[("name", name)],
            ),
        }
    }
}

/// What a member name stands for.
enum Member<'a> {
    Meta,
    File(Area),
    Theme(&'a str),
    Archive(&'a str),
    Grants(&'a str),
}

/// The kind of an allowed member name; `None` for every other name.
fn member(name: &str) -> Option<Member<'_>> {
    if name == META {
        return Some(Member::Meta);
    }
    if let Some(info) = AREAS
        .iter()
        .find(|info| info.file.is_some_and(|(file, _)| file == name))
    {
        return Some(Member::File(info.area));
    }
    if let Some(rest) = name.strip_prefix(THEMES) {
        let stem = rest.strip_suffix(".toml")?;
        return crate::themefile::stem_ok(stem).then_some(Member::Theme(stem));
    }
    let rest = name.strip_prefix(PLUGINS)?;
    if let Some(plugin) = rest.strip_suffix(ARCHIVE_SUFFIX) {
        return crate::plugin::valid_name(plugin).then_some(Member::Archive(plugin));
    }
    let plugin = rest.strip_suffix(GRANTS_SUFFIX)?;
    crate::plugin::valid_name(plugin).then_some(Member::Grants(plugin))
}

/// The size limit of an allowed member.
fn limit(name: &str) -> Option<usize> {
    Some(match member(name)? {
        Member::Meta => MAX_META,
        Member::File(area) => area.info().file.map_or(0, |(_, max)| max as usize),
        Member::Theme(_) => crate::themefile::MAX_FILE_BYTES as usize,
        Member::Archive(_) => crate::plugin::archive::MAX_ARCHIVE as usize,
        Member::Grants(_) => MAX_GRANTS,
    })
}

/// The name of the first member, if the data starts with a header that is not all zeros.
fn first_name(bytes: &[u8]) -> Option<&[u8]> {
    let header = bytes.get(..ustar::BLOCK)?;
    if header.iter().all(|&b| b == 0) {
        return None;
    }
    let name = &header[..ustar::MAX_NAME];
    Some(&name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())])
}

/// Reads an export file.
pub fn read(bytes: &[u8]) -> Result<Bundle, BundleError> {
    if bytes.len() as u64 > MAX_EXPORT_BYTES {
        return Err(BundleError::TooLarge);
    }
    // Another tar file is no export file (rather than a damaged one).
    if first_name(bytes).is_some_and(|name| name != META.as_bytes()) {
        return Err(BundleError::NotExport);
    }
    let members =
        ustar::read(bytes, MAX_EXPORT_BYTES, MAX_MEMBERS, limit).map_err(|error| match error {
            TarError::NotTar => BundleError::NotExport,
            TarError::TooLarge | TarError::TooMany => BundleError::TooLarge,
            other => BundleError::Tar(other),
        })?;
    let mut members = members.into_iter();
    let meta = match members.next() {
        Some((name, data)) if name == META => data,
        _ => return Err(BundleError::NotExport),
    };
    let meta = parse_meta(std::str::from_utf8(meta).map_err(|_| BundleError::NotExport)?)?;
    let mut texts = BTreeMap::new();
    let mut themes = Vec::new();
    let mut archives: Vec<(String, Vec<u8>)> = Vec::new();
    let mut grants: BTreeMap<String, String> = BTreeMap::new();
    for (name, data) in members {
        let text = || {
            std::str::from_utf8(data)
                .map(str::to_owned)
                .map_err(|_| BundleError::NotText(crate::hosts::printable(name)))
        };
        match member(name) {
            Some(Member::File(area)) => {
                texts.insert(area, text()?);
            }
            Some(Member::Theme(stem)) => themes.push((stem.to_owned(), text()?)),
            Some(Member::Archive(plugin)) => archives.push((plugin.to_owned(), data.to_vec())),
            Some(Member::Grants(plugin)) => {
                grants.insert(plugin.to_owned(), text()?);
            }
            // The archive reader refuses a second description and any other name.
            Some(Member::Meta) | None => {
                return Err(BundleError::Tar(TarError::Member(crate::hosts::printable(
                    name,
                ))))
            }
        }
    }
    let mut plugins = Vec::with_capacity(archives.len());
    for (name, archive) in archives {
        let grants = grants.remove(&name);
        plugins.push(PluginEntry {
            name,
            archive,
            grants,
        });
    }
    if !grants.is_empty() {
        return Err(BundleError::Damaged(ORPHAN_GRANTS));
    }
    let bundle = Bundle {
        meta,
        texts,
        themes,
        plugins,
    };
    check(&bundle)?;
    Ok(bundle)
}

/// What every bundle must hold together: counts, names, and the areas of the description match
/// the content (an area that is one file is listed exactly when its file is there; color schemes
/// and plugins may be listed without any, which means none).
fn check(bundle: &Bundle) -> Result<(), BundleError> {
    if bundle.themes.len() > crate::themefile::MAX_THEMES {
        return Err(BundleError::Damaged(TOO_MANY_THEMES));
    }
    if bundle.plugins.len() > crate::plugin::MAX_INSTALLED {
        return Err(BundleError::Damaged(TOO_MANY_PLUGINS));
    }
    let mut stems = BTreeSet::new();
    for (stem, _) in &bundle.themes {
        if !crate::themefile::stem_ok(stem) {
            return Err(BundleError::Damaged(BAD_NAME));
        }
        if !stems.insert(stem.as_str()) {
            return Err(BundleError::Damaged(NAME_TWICE));
        }
    }
    let mut names = BTreeSet::new();
    for plugin in &bundle.plugins {
        if !crate::plugin::valid_name(&plugin.name) {
            return Err(BundleError::Damaged(BAD_NAME));
        }
        if !names.insert(plugin.name.as_str()) {
            return Err(BundleError::Damaged(NAME_TWICE));
        }
    }
    for info in &AREAS {
        let listed = bundle.meta.areas.contains(&info.area);
        let present = match info.file {
            Some(_) => bundle.texts.contains_key(&info.area),
            None => match info.area {
                Area::Themes => !bundle.themes.is_empty(),
                Area::Plugins => !bundle.plugins.is_empty(),
                _ => false,
            },
        };
        if (present && !listed) || (listed && info.file.is_some() && !present) {
            return Err(BundleError::Damaged(AREAS_DIFFER));
        }
    }
    Ok(())
}

/// Reads the description. A missing or invalid `format` means the file is no export file; a
/// higher one is reported before anything else is looked at (a newer file may hold more).
fn parse_meta(text: &str) -> Result<Meta, BundleError> {
    let lines: Vec<&str> = text.lines().collect();
    let mut pairs: Vec<(String, Value)> = Vec::new();
    let mut broken = false;
    let mut index = 0;
    while index < lines.len() {
        let line = parse_line(lines[index]);
        index += 1;
        match line {
            Some(Line::Blank) => {}
            Some(Line::Pair(key, value)) => pairs.push((key, value)),
            Some(Line::ArrayStart(key, first)) => match scan_array(first, &lines[index..]) {
                Ok((items, used)) => {
                    index += used;
                    pairs.push((key, Value::Array(items)));
                }
                Err(skip) => {
                    index += skip;
                    broken = true;
                }
            },
            Some(Line::Table(_) | Line::TableArray(_)) | None => broken = true,
        }
    }
    let format = match pairs.iter().find(|(key, _)| key == "format") {
        Some((_, Value::Int(format))) if *format >= 1 => *format,
        _ => return Err(BundleError::NotExport),
    };
    if format > FORMAT {
        return Err(BundleError::Newer(format));
    }
    let damaged = BundleError::Damaged(BAD_DESCRIPTION);
    let mut seen = BTreeSet::new();
    let (mut patina, mut created, mut areas) = (None, None, None);
    for (key, value) in pairs {
        if broken || !seen.insert(key.clone()) {
            return Err(damaged);
        }
        match (key.as_str(), value) {
            ("format", _) => {}
            ("patina", Value::Str(text)) => {
                patina = Some(crate::hosts::printable_max(&text, MAX_VERSION_CHARS));
            }
            ("created", Value::Int(secs)) => created = Some(u64::try_from(secs).ok()),
            ("areas", Value::Array(ids)) => {
                let known: Option<BTreeSet<Area>> =
                    ids.iter().map(|id| Area::from_id(id)).collect();
                areas = Some(known);
            }
            _ => return Err(damaged),
        }
    }
    match (patina, created, areas) {
        (Some(patina), Some(Some(created)), Some(Some(areas))) => Ok(Meta {
            format,
            patina,
            created,
            areas,
        }),
        _ => Err(damaged),
    }
}

/// The text of the description.
fn meta_text(meta: &Meta) -> String {
    let areas: Vec<String> = meta.areas.iter().map(|area| area.id().to_owned()).collect();
    format!(
        "# Patina export file (Settings → Export & Import).\nformat = {}\npatina = {}\ncreated = {}\nareas = {}\n",
        meta.format,
        crate::config::quote(&crate::hosts::printable_max(&meta.patina, MAX_VERSION_CHARS)),
        meta.created.min(i64::MAX as u64),
        crate::config::array(&areas)
    )
}

/// Writes an export file: the description first, then the areas in the order of `AREAS`.
pub fn write(bundle: &Bundle) -> Result<Vec<u8>, BundleError> {
    check(bundle)?;
    let meta = meta_text(&bundle.meta);
    let mut members: Vec<(String, &[u8])> = vec![(META.to_owned(), meta.as_bytes())];
    for info in &AREAS {
        if let (Some((file, _)), Some(text)) = (info.file, bundle.texts.get(&info.area)) {
            members.push((file.to_owned(), text.as_bytes()));
        }
    }
    for (stem, text) in &bundle.themes {
        members.push((format!("{THEMES}{stem}.toml"), text.as_bytes()));
    }
    for plugin in &bundle.plugins {
        let name = &plugin.name;
        members.push((
            format!("{PLUGINS}{name}{ARCHIVE_SUFFIX}"),
            plugin.archive.as_slice(),
        ));
        if let Some(grants) = &plugin.grants {
            members.push((format!("{PLUGINS}{name}{GRANTS_SUFFIX}"), grants.as_bytes()));
        }
    }
    if members.len() > MAX_MEMBERS {
        return Err(BundleError::TooLarge);
    }
    for (name, data) in &members {
        match limit(name) {
            Some(max) if data.len() <= max => {}
            Some(_) => return Err(BundleError::TooLarge),
            None => {
                return Err(BundleError::Tar(TarError::Member(crate::hosts::printable(
                    name,
                ))))
            }
        }
    }
    let list: Vec<(&str, &[u8])> = members
        .iter()
        .map(|(name, data)| (name.as_str(), *data))
        .collect();
    let bytes = ustar::write(&list).map_err(BundleError::Tar)?;
    if bytes.len() as u64 > MAX_EXPORT_BYTES {
        return Err(BundleError::TooLarge);
    }
    Ok(bytes)
}

/// The format an export of `areas` is written in: 5 when it holds VPN profiles, else 4 when it
/// holds the workspaces, else 3 when it holds the SSH tunnels, else 2 when it holds the rules,
/// else 1 (an older version then says "made by a newer Patina" instead of "damaged").
pub fn format_for(areas: &BTreeSet<Area>) -> i64 {
    if areas.contains(&Area::Vpn) {
        5
    } else if areas.contains(&Area::Workspaces) {
        4
    } else if areas.contains(&Area::Tunnels) {
        3
    } else if areas.contains(&Area::Rules) {
        2
    } else {
        1
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small bundle with every area.
    pub(crate) fn sample() -> Bundle {
        let archive = crate::plugin::fixtures::unsigned(
            crate::plugin::fixtures::MANIFEST,
            crate::plugin::fixtures::WASM,
        );
        Bundle {
            meta: Meta {
                format: FORMAT,
                patina: "0.9.0".into(),
                created: 1_766_500_000,
                areas: Area::ALL.into_iter().collect(),
            },
            texts: [
                (Area::Settings, "[general]\nlanguage = \"de\"\n".to_owned()),
                (Area::Snippets, String::new()),
                (Area::Rules, "[automatic]\nenabled = false\n".to_owned()),
                (Area::Layouts, "# none\n".to_owned()),
                (
                    Area::Hosts,
                    "[[list]]\nname = \"a\"\nhosts = [\"h1\"]\n".to_owned(),
                ),
                (
                    Area::Selections,
                    r#"{"version": 1, "selections": [{"name": "A", "hosts": ["h1"]}]}"#.to_owned(),
                ),
                (
                    Area::Tunnels,
                    "[[tunnel]]\nname = \"db\"\nkind = \"local\"\nhost = \"h1\"\nlisten = 5432\ntarget = \"db.internal\"\ntarget_port = 5432\n".to_owned(),
                ),
                (
                    Area::Workspaces,
                    "[[workspace]]\nname = \"Lab\"\nlayout = \"Ops\"\nhosts = [\"h1\"]\n".to_owned(),
                ),
                (
                    Area::Vpn,
                    crate::vpn::file::serialize(&[crate::vpn::file::tests::sample()]),
                ),
            ]
            .into_iter()
            .collect(),
            themes: vec![("my-theme".into(), "name = \"Mine\"\n".into())],
            plugins: vec![PluginEntry {
                name: "demo".into(),
                archive,
                grants: Some("enabled = true\nrights = [\"hosts\"]\n".into()),
            }],
        }
    }

    /// An archive with the description of `areas` first, then `members`.
    fn archive(areas: &[&str], members: &[(&str, &[u8])]) -> Vec<u8> {
        let ids: Vec<String> = areas.iter().map(|id| (*id).to_owned()).collect();
        let meta = format!(
            "format = 1\npatina = \"0.9.0\"\ncreated = 1\nareas = {}\n",
            crate::config::array(&ids)
        );
        let mut all: Vec<(&str, &[u8])> = vec![(META, meta.as_bytes())];
        all.extend_from_slice(members);
        ustar::write(&all).unwrap()
    }

    #[test]
    fn a_written_bundle_reads_back() {
        let bundle = sample();
        let bytes = write(&bundle).unwrap();
        assert_eq!(read(&bytes), Ok(bundle.clone()));
        let members =
            ustar::read(&bytes, MAX_EXPORT_BYTES, MAX_MEMBERS, |_| Some(1 << 23)).unwrap();
        let names: Vec<&str> = members.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                META,
                "config.toml",
                "snippets.toml",
                "rules.toml",
                "layouts.toml",
                "hosts.toml",
                "broadcast-selections.json",
                "tunnels.toml",
                "workspaces.toml",
                "vpn.toml",
                "themes/my-theme.toml",
                "plugins/demo.patina-plugin",
                "plugins/demo.grants.toml"
            ]
        );
        // Only some areas; color schemes listed without any.
        let mut small = sample();
        small.meta.areas = [Area::Settings, Area::Themes].into_iter().collect();
        small.texts.retain(|area, _| *area == Area::Settings);
        small.themes.clear();
        small.plugins.clear();
        assert_eq!(read(&write(&small).unwrap()), Ok(small));
        // A plugin without suggested rights.
        let mut bare = sample();
        bare.plugins[0].grants = None;
        assert_eq!(read(&write(&bare).unwrap()), Ok(bare));
    }

    #[test]
    fn the_description_must_come_first_and_match() {
        let config: &[u8] = b"[general]\n";
        // Another tar file.
        let other = ustar::write(&[("config.toml", config)]).unwrap();
        assert_eq!(read(&other), Err(BundleError::NotExport));
        // An area listed without its file, a file not listed.
        assert_eq!(
            read(&archive(
                &["settings", "snippets"],
                &[("config.toml", config)]
            )),
            Err(BundleError::Damaged(AREAS_DIFFER))
        );
        assert_eq!(
            read(&archive(&[], &[("config.toml", config)])),
            Err(BundleError::Damaged(AREAS_DIFFER))
        );
        assert!(read(&archive(&["settings"], &[("config.toml", config)])).is_ok());
        // Unknown area, unknown key, missing key, a table, a key twice.
        for meta in [
            "format = 1\npatina = \"x\"\ncreated = 1\nareas = [\"session\"]\n",
            "format = 1\npatina = \"x\"\ncreated = 1\nareas = []\nextra = 1\n",
            "format = 1\npatina = \"x\"\nareas = []\n",
            "format = 1\npatina = \"x\"\ncreated = -1\nareas = []\n",
            "format = 1\npatina = \"x\"\ncreated = 1\nareas = []\n[more]\n",
            "format = 1\npatina = \"x\"\npatina = \"y\"\ncreated = 1\nareas = []\n",
            "format = 1\npatina = 2\ncreated = 1\nareas = []\n",
        ] {
            let bytes = ustar::write(&[(META, meta.as_bytes())]).unwrap();
            assert_eq!(
                read(&bytes),
                Err(BundleError::Damaged(BAD_DESCRIPTION)),
                "{meta}"
            );
        }
        for meta in ["", "patina = \"x\"\n", "format = 0\n", "format = \"1\"\n"] {
            let bytes = ustar::write(&[(META, meta.as_bytes())]).unwrap();
            assert_eq!(read(&bytes), Err(BundleError::NotExport), "{meta:?}");
        }
        let bytes = ustar::write(&[(META, b"\xff")]).unwrap();
        assert_eq!(read(&bytes), Err(BundleError::NotExport));
        // An empty export (nothing chosen) is fine.
        let empty = ustar::write(&[(
            META,
            b"format = 1\npatina = \"0.9.0\"\ncreated = 1\nareas = []\n",
        )])
        .unwrap();
        let bundle = read(&empty).unwrap();
        assert!(bundle.meta.areas.is_empty() && bundle.texts.is_empty());
        // The version is shown from the file: printable, short.
        let odd = ustar::write(&[(
            META,
            "format = 1\npatina = \"1.0\\u001b[31m and a very long text\"\ncreated = 1\nareas = []\n"
                .as_bytes(),
        )])
        .unwrap();
        let patina = read(&odd).unwrap().meta.patina;
        // At most `MAX_VERSION_CHARS` of it, and the mark that it was cut.
        assert_eq!(patina.chars().count(), MAX_VERSION_CHARS + 1);
        assert!(patina.ends_with('…') && !patina.chars().any(crate::cleantext::is_hidden));
    }

    #[test]
    fn a_newer_format_is_named() {
        // Whatever else the newer file holds.
        let bytes = ustar::write(&[(META, b"format = 6\nsomething = \"new\"\n[table]\n")]).unwrap();
        assert_eq!(read(&bytes), Err(BundleError::Newer(6)));
        assert!(BundleError::Newer(6).message().contains('6'));
    }

    #[test]
    fn foreign_members_are_refused() {
        let x: &[u8] = b"x";
        for name in [
            "../config.toml",
            "/etc/passwd",
            "themes/a b.toml",
            "themes/a.json",
            "themes/",
            "themes/sub/a.toml",
            "plugins/X.patina-plugin",
            "plugins/a.b.patina-plugin",
            "plugins/demo.zip",
            "session.json",
            "host-history.json",
            "keys.toml",
        ] {
            assert!(
                matches!(
                    read(&archive(&[], &[(name, x)])),
                    Err(BundleError::Tar(TarError::Member(_)))
                ),
                "{name}"
            );
        }
        // A link, a folder.
        for typeflag in [b'2', b'5'] {
            let mut bytes = archive(&["settings"], &[("config.toml", x)]);
            let header = 2 * ustar::BLOCK;
            bytes[header + 156] = typeflag;
            let sum = ustar::checksum(&bytes[header..header + ustar::BLOCK]);
            bytes[header + 148..header + 156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            assert!(
                matches!(read(&bytes), Err(BundleError::Tar(TarError::Member(_)))),
                "{typeflag}"
            );
        }
        // Rights without the plugin, a member twice.
        assert_eq!(
            read(&archive(&[], &[("plugins/demo.grants.toml", x)])),
            Err(BundleError::Damaged(ORPHAN_GRANTS))
        );
        assert!(matches!(
            read(&archive(
                &["settings"],
                &[("config.toml", x), ("config.toml", x)]
            )),
            Err(BundleError::Tar(TarError::Duplicate(_)))
        ));
        assert!(matches!(
            read(&archive(&[], &[(META, x)])),
            Err(BundleError::Tar(TarError::Duplicate(_)))
        ));
    }

    #[test]
    fn sizes_and_counts_are_limited() {
        let big = vec![b'#'; crate::themefile::MAX_FILE_BYTES as usize + 1];
        assert_eq!(
            read(&archive(&["themes"], &[("themes/big.toml", &big)])),
            Err(BundleError::TooLarge)
        );
        let names: Vec<String> = (0..=crate::themefile::MAX_THEMES)
            .map(|n| format!("themes/t{n}.toml"))
            .collect();
        let members: Vec<(&str, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), &b"name = \"x\"\n"[..]))
            .collect();
        assert_eq!(
            read(&archive(&["themes"], &members)),
            Err(BundleError::Damaged(TOO_MANY_THEMES))
        );
        let names: Vec<String> = (0..MAX_MEMBERS)
            .map(|n| format!("themes/t{n}.toml"))
            .collect();
        let members: Vec<(&str, &[u8])> =
            names.iter().map(|name| (name.as_str(), &b""[..])).collect();
        assert_eq!(
            read(&archive(&["themes"], &members)),
            Err(BundleError::TooLarge)
        );
        let oversized = vec![0u8; MAX_EXPORT_BYTES as usize + 1];
        assert_eq!(read(&oversized), Err(BundleError::TooLarge));
        // Writing keeps the same limits.
        let mut bundle = sample();
        bundle.themes[0].1 = String::from_utf8(big).unwrap();
        assert_eq!(write(&bundle), Err(BundleError::TooLarge));
        let mut bundle = sample();
        bundle.themes.push(bundle.themes[0].clone());
        assert_eq!(write(&bundle), Err(BundleError::Damaged(NAME_TWICE)));
        let mut bundle = sample();
        bundle.plugins[0].name = "Bad".into();
        assert_eq!(write(&bundle), Err(BundleError::Damaged(BAD_NAME)));
        let mut bundle = sample();
        bundle.texts.remove(&Area::Snippets);
        assert_eq!(write(&bundle), Err(BundleError::Damaged(AREAS_DIFFER)));
    }

    #[test]
    fn text_members_must_be_text() {
        let error = read(&archive(&["hosts"], &[("hosts.toml", b"\xff\xfe")])).unwrap_err();
        assert_eq!(error, BundleError::NotText("hosts.toml".into()));
        assert!(error.message().contains("hosts.toml"));
        // A plugin archive is bytes.
        assert!(read(&archive(
            &["plugins"],
            &[("plugins/demo.patina-plugin", b"\xff")]
        ))
        .is_ok());
    }

    #[test]
    fn garbage_is_no_export_file() {
        for bytes in [&b""[..], b"hello", &[0u8; 1024], b"PK\x03\x04"] {
            assert_eq!(read(bytes), Err(BundleError::NotExport), "{bytes:?}");
        }
        let mut cut = write(&sample()).unwrap();
        cut.truncate(3 * ustar::BLOCK + 10);
        assert!(read(&cut).is_err());
    }

    #[test]
    fn every_message_is_translated() {
        use crate::i18n::tests::{assert_translated, has_german};
        assert_translated(include_str!("bundle.rs"));
        for what in [
            BAD_DESCRIPTION,
            AREAS_DIFFER,
            ORPHAN_GRANTS,
            TOO_MANY_THEMES,
            TOO_MANY_PLUGINS,
            NAME_TWICE,
            BAD_NAME,
            BAD_HEADER,
        ] {
            assert!(has_german(what), "missing German text: {what}");
        }
    }

    /// The committed fuzz seeds stay valid export files.
    #[test]
    fn the_fuzz_seeds_are_export_files() {
        let full = read(include_bytes!("../../fuzz/corpus/export_file/full-seed")).unwrap();
        assert_eq!(full.meta.areas.len(), AREAS.len());
        assert_eq!(full.plugins.len(), 1);
        assert!(full.plugins[0].grants.is_some());
        assert!(crate::plugin::archive::parse(&full.plugins[0].archive).is_ok());
        let settings = read(include_bytes!(
            "../../fuzz/corpus/export_file/settings-only-seed"
        ))
        .unwrap();
        assert_eq!(
            settings.meta.areas,
            [Area::Settings].into_iter().collect::<BTreeSet<_>>()
        );
        assert_eq!(
            read(include_bytes!(
                "../../fuzz/corpus/export_file/newer-format-seed"
            )),
            Err(BundleError::Newer(6))
        );
    }

    #[test]
    fn only_an_export_with_rules_tunnels_or_workspaces_needs_a_newer_format() {
        let without: BTreeSet<Area> = [Area::Settings, Area::Snippets].into_iter().collect();
        assert_eq!(format_for(&without), 1);
        let with: BTreeSet<Area> = [Area::Settings, Area::Rules].into_iter().collect();
        assert_eq!(format_for(&with), 2);
        let tunnels: BTreeSet<Area> = [Area::Settings, Area::Tunnels].into_iter().collect();
        assert_eq!(format_for(&tunnels), 3);
        let both: BTreeSet<Area> = [Area::Rules, Area::Tunnels].into_iter().collect();
        assert_eq!(format_for(&both), 3);
        let workspaces: BTreeSet<Area> = [Area::Tunnels, Area::Workspaces].into_iter().collect();
        assert_eq!(format_for(&workspaces), 4);
        let vpn: BTreeSet<Area> = [Area::Settings, Area::Vpn].into_iter().collect();
        assert_eq!(format_for(&vpn), 5);
        assert_eq!(format_for(&Area::ALL.into_iter().collect()), FORMAT);
        // A file of 0.10 (format 1) is still read.
        let old = ustar::write(&[(
            META,
            b"format = 1\npatina = \"0.10.0\"\ncreated = 1\nareas = []\n",
        )])
        .unwrap();
        assert_eq!(read(&old).unwrap().meta.format, 1);
    }
}
