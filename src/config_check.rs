// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina --check-config`: reads the user's settings, lists, colour schemes and plugins as a
//! start does and prints the notices a start would show. Writes nothing (no migration, no
//! backup); for checks after an upgrade and for bug reports.

use std::path::Path;

use crate::i18n::{fill, tr};

/// The notices of the files beside `config` (the config file) and of the plugins in `data`.
pub fn notices(config: &Path, data: Option<&Path>) -> Vec<String> {
    let mut notices = crate::themefile::reload(Some(&crate::themefile::beside(config)));
    notices.extend(crate::config::load_from(config).notices);
    // The side files: each module has its own `reload_from` and `Reload`.
    macro_rules! side {
        ($($module:ident)::+) => {
            match $($module)::+::reload_from(&$($module)::+::path_beside(config)) {
                $($module)::+::Reload::Loaded(loaded) => notices.extend(loaded.notices),
                $($module)::+::Reload::Unusable(notice) => notices.push(notice),
                $($module)::+::Reload::Missing => {}
            }
        };
    }
    side!(crate::snippets);
    side!(crate::rules::file);
    side!(crate::tunnels::file);
    side!(crate::workspaces);
    side!(crate::layouts);
    let hosts = config.with_file_name("hosts.toml");
    match crate::hosts::lists::load_file(&hosts) {
        Ok(_) => notices.extend(crate::hosts::lists::newer_notice_at(&hosts)),
        Err(error) => notices.push(error),
    }
    let selections = config.with_file_name(crate::broadcast_saved::FILE_NAME);
    notices.extend(crate::broadcast_saved::Store::open(Some(selections)).1);
    if let Some(data) = data {
        let (installed, problems) = crate::plugin::install::list(data);
        notices.extend(
            problems
                .iter()
                .map(|problem| fill(tr("Plugins: {problem}"), &[("problem", problem)])),
        );
        // The plugins' settings files are in `<config home>/patina/plugin-settings/`.
        let home = config.parent().and_then(Path::parent).unwrap_or(config);
        for plugin in &installed {
            let path = crate::plugin::settings::values_path(home, plugin.name());
            let loaded = crate::plugin::settings::load(&path, &plugin.manifest.settings);
            notices.extend(loaded.problems.iter().map(|(key, _)| {
                fill(
                    tr("Plugin “{plugin}”: the setting “{key}” is not valid and uses its default."),
                    &[("plugin", plugin.name()), ("key", key)],
                )
            }));
        }
    }
    notices
}

/// Runs the check; the exit code: 0 without a notice, 1 with notices, 2 without a config folder.
pub fn run() -> i32 {
    let Some(config) = crate::config::config_path() else {
        eprintln!(
            "{}",
            tr("No config folder: neither XDG_CONFIG_HOME nor HOME is set.")
        );
        return 2;
    };
    // In the language of the settings, as a start would show them.
    crate::apply_language(crate::config::load_from(&config).settings.general.language);
    let notices = notices(&config, crate::plugin::data_dir().as_deref());
    println!(
        "{}",
        fill(
            tr("Config folder: {path}"),
            &[(
                "path",
                &config.parent().unwrap_or(&config).display().to_string()
            )]
        )
    );
    if notices.is_empty() {
        println!("{}", tr("No problems found."));
        return 0;
    }
    println!("{}", tr("Problems:"));
    for notice in &notices {
        println!("  {notice}");
    }
    1
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::notices;
    use crate::test_dir::TempDir;

    #[test]
    fn a_clean_folder_has_no_notices_and_problems_are_listed_without_writing() {
        let temp = TempDir::new();
        let config = temp.0.join("patina/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        // Nothing there at all: nothing to report.
        assert_eq!(
            notices(&config, Some(&temp.0.join("data"))),
            Vec::<String>::new()
        );
        fs::write(&config, "version = 1\n[general]\nlanguage = \"xx\"\n").unwrap();
        fs::write(
            config.with_file_name("snippets.toml"),
            "version = 1\n[[snippet]]\nname = \"a\"\ntext = \"x\"\ncolour = 1\n",
        )
        .unwrap();
        let found = notices(&config, None);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("general.language"), "{found:?}");
        // Read only: no backup, no migration.
        let names: Vec<_> = fs::read_dir(config.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
    }
}
