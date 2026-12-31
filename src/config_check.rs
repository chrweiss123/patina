// SPDX-License-Identifier: GPL-3.0-or-later
//! `patina --check-config`: reads the user's settings, lists, host info, serial consoles, AI
//! levels, colour schemes, plugins (with their settings and stored data) and team libraries as a
//! start does and prints the notices a start would show. Changes none of the user's files (no
//! migration, no backup); for checks after an upgrade and for bug reports.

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
    // The inventory: its own notices (entries left out, an unreadable file) and the host info.
    let mut inventory = crate::inventory_app::InventoryApp::open(
        Some(config.with_file_name(crate::inventory_store::FILE)),
        None,
    );
    notices.extend(inventory.take_notices());
    notices.extend(crate::host_info_app::dropped_notice(inventory.info().1));
    let selections = config.with_file_name(crate::modules::broadcast::saved::FILE_NAME);
    notices.extend(crate::modules::broadcast::saved::Store::open(Some(selections)).1);
    match crate::serial::load(&config.with_file_name(crate::serial::FILE_NAME)) {
        Ok(parsed) if parsed.dropped > 0 || parsed.newer => notices.push(
            tr("serial.toml: some lines could not be read and would be lost on the next save.")
                .to_owned(),
        ),
        Ok(_) => {}
        Err(notice) => notices.push(notice),
    }
    notices.extend(
        crate::modules::ai::levels::load(&crate::modules::ai::levels::path_beside(config)).1,
    );
    if let Some(data) = data {
        let (installed, problems) = crate::plugin::install::list(data);
        notices.extend(
            problems
                .iter()
                .map(|problem| fill(tr("Plugins: {problem}"), &[("problem", problem)])),
        );
        for plugin in &installed {
            let name = plugin.id();
            match crate::plugin::store::check(data, name) {
                Some(crate::plugin::store::Unreadable::Corrupt(why)) => notices.push(fill(
                    tr("Plugin “{plugin}”: its stored data cannot be used: {why}"),
                    &[("plugin", name), ("why", &why)],
                )),
                Some(crate::plugin::store::Unreadable::Newer(version)) => notices.push(fill(
                    tr("Plugin “{plugin}”: its stored data is from a newer Patina (format {version}) and is not used."),
                    &[("plugin", name), ("version", &version.to_string())],
                )),
                None => {}
            }
            let (_, problems) = crate::plugin::values::Values::load(data, &plugin.package.manifest);
            notices.extend(problems.iter().map(|problem| {
                fill(
                    tr("Plugin “{plugin}”: {message}"),
                    &[("plugin", name), ("message", problem)],
                )
            }));
        }
        let (_, unreadable) =
            crate::library::store::load_all(&data.join(crate::library::store::DIR));
        if unreadable > 0 {
            notices.push(crate::i18n::count_text(
                unreadable,
                "1 library folder could not be read; Patina leaves it alone.",
                "{count} library folders could not be read; Patina leaves them alone.",
            ));
        }
    }
    notices
}

/// The report printed for `notices` (one line each: a notice may quote the files, and the
/// terminal must not take an escape sequence from them).
fn report(folder: &Path, notices: &[String]) -> String {
    let mut out = fill(
        tr("Config folder: {path}"),
        &[(
            "path",
            &crate::cleantext::one_line(&folder.display().to_string()),
        )],
    ) + "\n";
    if notices.is_empty() {
        return out + tr("No problems found.") + "\n";
    }
    out = out + tr("Problems:") + "\n";
    for notice in notices {
        out += &format!("  {}\n", crate::cleantext::one_line(notice));
    }
    out
}

/// The language setting a command line report is shown in: the one of the settings file, unless
/// the folders of an earlier version are still in place (3.0 reads none of their files).
fn language_setting(
    config: Option<&std::path::Path>,
    pending: bool,
) -> crate::config::LanguageSetting {
    config
        .filter(|_| !pending)
        .map(|path| crate::config::load_from(path).settings.general.language)
        .unwrap_or_default()
}

/// Sets the language of a command line report (`--check-config`, `--check-policy`,
/// `--first-start`), as a start would show its texts.
pub fn apply_cli_language() {
    let pending = crate::first_start::Bases::from_env()
        .is_some_and(|bases| crate::first_start::pending(&bases));
    let config = crate::config::config_path();
    crate::apply_language(language_setting(config.as_deref(), pending));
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
    apply_cli_language();
    // Before the first start of 3.0 the folder holds the files of an earlier version: 3.0 reads none.
    if crate::first_start::Bases::from_env()
        .is_some_and(|bases| crate::first_start::pending(&bases))
    {
        // The settings in the folder are not 3.0's: the language of the system.
        crate::i18n::set_language(crate::i18n::detect_system_language());
        println!(
            "{}",
            tr("Patina 3.0 has not renamed the folders of your earlier version yet: start Patina or run patina --first-start")
        );
        return 1;
    }
    let notices = notices(&config, crate::plugin::data_dir().as_deref());
    print!("{}", report(config.parent().unwrap_or(&config), &notices));
    i32::from(!notices.is_empty())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::notices;
    use crate::test_dir::TempDir;

    #[test]
    fn a_report_is_shown_in_the_language_of_the_settings() {
        use crate::config::LanguageSetting;
        let temp = TempDir::new();
        let config = temp.0.join("patina/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        let mut settings = crate::config::Settings::default();
        settings.general.language = LanguageSetting::German;
        crate::settings_app::file::write(
            &config,
            &settings,
            &mut crate::config::Backups::default(),
        )
        .unwrap();
        assert_eq!(
            super::language_setting(Some(&config), false),
            LanguageSetting::German
        );
        // The file of an earlier version is not read, and no file is no setting.
        assert_eq!(
            super::language_setting(Some(&config), true),
            LanguageSetting::Auto
        );
        assert_eq!(super::language_setting(None, false), LanguageSetting::Auto);
    }

    #[test]
    fn the_report_has_one_line_per_notice_without_control_characters() {
        let folder = std::path::Path::new("/home/u/.config/patina");
        assert!(super::report(folder, &[]).ends_with("No problems found.\n"));
        let text = super::report(folder, &["a\x1b]52;c;eA==\x07\nb".to_owned()]);
        assert!(!text.contains('\x1b') && !text.contains('\x07'), "{text:?}");
        assert!(text.ends_with("Problems:\n  a]52;c;eA== b\n"), "{text:?}");
    }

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
        fs::write(&config, "version = 1\n").unwrap();
        fs::write(
            config.with_file_name("settings.toml"),
            "[general]\nlanguage = \"xx\"\n",
        )
        .unwrap();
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
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn the_settings_of_2_3_are_checked_too() {
        let temp = TempDir::new();
        let config = temp.0.join("patina/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        let own = config.with_file_name("settings.toml");
        let good = "[terminal]\nlink_modifier = \"off\"\nfiles_follow = true\n\
                    [notifications]\nagents = true\nagent_quiet_secs = 0\n";
        fs::write(&config, "version = 1\n").unwrap();
        fs::write(&own, good).unwrap();
        assert_eq!(notices(&config, None), Vec::<String>::new());
        let bad = "[terminal]\nlink_modifier = \"shift\"\n\
                   [notifications]\nagent_quiet_secs = \"soon\"\n";
        fs::write(&own, bad).unwrap();
        let found = notices(&config, None);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("terminal.link_modifier"), "{found:?}");
        assert!(
            found[1].contains("notifications.agent_quiet_secs"),
            "{found:?}"
        );
        // Still read only.
        assert_eq!(fs::read_to_string(&own).unwrap(), bad);
    }
}
