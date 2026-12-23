// SPDX-License-Identifier: GPL-3.0-or-later
//! "Check for updates now" on the General page of the settings: one check at once through
//! `updater::check` (the same single request as the automatic check), also when the automatic
//! check is switched off. Nothing is downloaded or installed from here; a newer version opens
//! the update banner (not while an update is being installed). The application keeps the
//! state (a check survives closing the dialog) and shows it in the dialog.

use crate::i18n::{fill, tr};
use crate::updater::{self, Available};

/// The state of the manual check.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ManualCheck {
    #[default]
    Idle,
    /// The request is under way (the button is disabled meanwhile).
    Checking,
    UpToDate,
    /// A newer version, offered in the update banner.
    Found(Available),
    /// A newer version the banner does not offer (an update is being installed, or "Later"
    /// closed it): the line does not point to the banner.
    FoundWithoutBanner(Available),
    /// The newest version is installed already (by this instance); a restart uses it.
    Installed(String),
    Failed(String),
}

/// The state after a check. `installed`: the version this instance installed already.
pub fn finished(result: Result<Option<Available>, String>, installed: Option<&str>) -> ManualCheck {
    match result {
        Ok(None) => ManualCheck::UpToDate,
        Ok(Some(available)) => match installed {
            Some(version) if !updater::is_newer(&available.version, version) => {
                ManualCheck::Installed(version.to_owned())
            }
            _ => ManualCheck::Found(available),
        },
        Err(error) => ManualCheck::Failed(error),
    }
}

impl ManualCheck {
    /// The state when the settings dialog opens: a finished result is not shown again, a
    /// running check is.
    pub fn reopened(&self) -> ManualCheck {
        match self {
            ManualCheck::Checking => ManualCheck::Checking,
            _ => ManualCheck::Idle,
        }
    }

    /// The state after the update banner changed: the line points to "Update now" only while
    /// the banner offers this version (`offered`); a version this instance installed since
    /// (`installed`) shows as installed.
    pub fn follow_banner(&self, offered: Option<&Available>, installed: Option<&str>) -> Self {
        let (ManualCheck::Found(available) | ManualCheck::FoundWithoutBanner(available)) = self
        else {
            return self.clone();
        };
        match installed {
            Some(version) if !updater::is_newer(&available.version, version) => {
                ManualCheck::Installed(version.to_owned())
            }
            _ if offered == Some(available) => ManualCheck::Found(available.clone()),
            _ => ManualCheck::FoundWithoutBanner(available.clone()),
        }
    }

    /// The line below the button; `None` before and during a check.
    pub fn status(&self) -> Option<String> {
        match self {
            ManualCheck::Idle | ManualCheck::Checking => None,
            ManualCheck::UpToDate => Some(tr("Patina is up to date.").to_owned()),
            ManualCheck::Found(available) if available.installable() => Some(fill(
                tr("Patina {version} is available: “Update now” is at the top of the window."),
                &[("version", &available.version)],
            )),
            ManualCheck::FoundWithoutBanner(available) if available.installable() => Some(fill(
                tr("Patina {version} is available."),
                &[("version", &available.version)],
            )),
            ManualCheck::Found(available) | ManualCheck::FoundWithoutBanner(available) => {
                Some(fill(
                    tr("Patina {version} is available. {hint}"),
                    &[
                        ("version", &available.version),
                        ("hint", &available.manual_hint()),
                    ],
                ))
            }
            ManualCheck::Installed(installed) => Some(fill(
                tr("Patina {version} is installed. Restart Patina to use it."),
                &[("version", installed)],
            )),
            ManualCheck::Failed(error) => {
                Some(fill(tr("Check failed: {error}"), &[("error", error)]))
            }
        }
    }
}

/// Why the button cannot be used, if the page does not say it already: debug builds never
/// check. `None` also with `PATINA_NO_UPDATE=1` (`env_off`): the row above explains that.
pub fn blocked_hint(debug: bool, env_off: bool) -> Option<String> {
    (debug && !env_off).then(|| tr("Debug builds do not check for updates.").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::{Asset, InstallKind, RepoTool};

    fn offer(version: &str, kind: InstallKind, with_asset: bool) -> Available {
        Available {
            tag: format!("v{version}"),
            version: version.to_owned(),
            kind,
            asset: with_asset.then(|| Asset {
                name: format!("patina_{version}_amd64.deb"),
                url: "https://example.invalid/p".into(),
                signature_url: "https://example.invalid/p.minisig".into(),
            }),
        }
    }

    #[test]
    fn a_check_ends_up_to_date_found_installed_or_failed() {
        assert_eq!(finished(Ok(None), None), ManualCheck::UpToDate);
        let deb = offer("9.9.9", InstallKind::Deb, true);
        assert_eq!(
            finished(Ok(Some(deb.clone())), None),
            ManualCheck::Found(deb.clone())
        );
        // This instance installed that version (or a newer one) already.
        assert_eq!(
            finished(Ok(Some(deb.clone())), Some("9.9.9")),
            ManualCheck::Installed("9.9.9".into())
        );
        assert_eq!(
            finished(Ok(Some(deb.clone())), Some("9.10.0")),
            ManualCheck::Installed("9.10.0".into())
        );
        assert_eq!(
            finished(Ok(Some(deb.clone())), Some("9.9.8")),
            ManualCheck::Found(deb)
        );
        assert_eq!(
            finished(Err("offline".into()), None),
            ManualCheck::Failed("offline".into())
        );
    }

    #[test]
    fn the_status_line_says_what_was_found() {
        assert_eq!(ManualCheck::Idle.status(), None);
        assert_eq!(ManualCheck::Checking.status(), None);
        assert!(ManualCheck::UpToDate
            .status()
            .is_some_and(|s| s.contains("up to date")));
        let installable = ManualCheck::Found(offer("9.9.9", InstallKind::Deb, true));
        let status = installable.status().unwrap();
        assert!(
            status.contains("9.9.9") && status.contains("Update now"),
            "{status}"
        );
        // Without self-update: the hint of the install kind.
        let repo = ManualCheck::Found(offer("9.9.9", InstallKind::Repo(RepoTool::Dnf), false));
        let status = repo.status().unwrap();
        assert!(
            status.contains("9.9.9") && status.contains("dnf") && !status.contains("Update now"),
            "{status}"
        );
        // The banner does not offer it (an install is under way): no pointer to the banner.
        let busy = ManualCheck::FoundWithoutBanner(offer("9.9.9", InstallKind::Deb, true));
        let status = busy.status().unwrap();
        assert!(
            status.contains("9.9.9") && !status.contains("Update now"),
            "{status}"
        );
        let status = ManualCheck::Installed("9.9.9".into()).status().unwrap();
        assert!(
            status.contains("9.9.9") && status.contains("Restart"),
            "{status}"
        );
        let status = ManualCheck::Failed("timed out".into()).status().unwrap();
        assert!(status.contains("timed out"), "{status}");
    }

    #[test]
    fn opening_the_dialog_forgets_a_finished_check_but_not_a_running_one() {
        assert_eq!(ManualCheck::Checking.reopened(), ManualCheck::Checking);
        for done in [
            ManualCheck::Idle,
            ManualCheck::UpToDate,
            ManualCheck::Failed("x".into()),
            ManualCheck::Installed("9.9.9".into()),
            ManualCheck::Found(offer("9.9.9", InstallKind::Deb, true)),
            ManualCheck::FoundWithoutBanner(offer("9.9.9", InstallKind::Deb, true)),
        ] {
            assert_eq!(done.reopened(), ManualCheck::Idle, "{done:?}");
        }
    }

    #[test]
    fn the_found_version_points_to_the_banner_only_while_it_offers_it() {
        let deb = offer("9.9.9", InstallKind::Deb, true);
        let found = ManualCheck::Found(deb.clone());
        let without = ManualCheck::FoundWithoutBanner(deb.clone());
        // "Update now" or "Later" was pressed: the banner shows something else or nothing.
        assert_eq!(found.follow_banner(None, None), without);
        // The banner offers it again.
        assert_eq!(without.follow_banner(Some(&deb), None), found);
        assert_eq!(found.follow_banner(Some(&deb), None), found);
        // It offers another version.
        let other = offer("9.9.10", InstallKind::Deb, true);
        assert_eq!(found.follow_banner(Some(&other), None), without);
        // The install finished: the line says so.
        assert_eq!(
            without.follow_banner(None, Some("9.9.9")),
            ManualCheck::Installed("9.9.9".into())
        );
        // An older install does not count.
        assert_eq!(without.follow_banner(None, Some("9.9.8")), without);
        // Other results stay as they are.
        for unrelated in [
            ManualCheck::Idle,
            ManualCheck::Checking,
            ManualCheck::UpToDate,
            ManualCheck::Installed("9.9.9".into()),
            ManualCheck::Failed("x".into()),
        ] {
            assert_eq!(unrelated.follow_banner(None, Some("9.9.9")), unrelated);
        }
    }

    #[test]
    fn debug_builds_explain_the_disabled_button() {
        assert!(blocked_hint(true, false).is_some_and(|hint| hint.contains("Debug builds")));
        // PATINA_NO_UPDATE=1: the row of the automatic check explains it already.
        assert_eq!(blocked_hint(true, true), None);
        assert_eq!(blocked_hint(false, true), None);
        assert_eq!(blocked_hint(false, false), None);
    }
}
