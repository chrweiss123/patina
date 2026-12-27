// SPDX-License-Identifier: GPL-3.0-or-later
//! Trusted plugin sources in the application: marking repositories and signing keys trusted (a
//! user action on the Plugins page, saved in the repository file), and installing a reviewed
//! plugin from a trusted source at once, without showing the review (`plugin::trusted` decides).

use iced::Task;

use crate::i18n::{fill, tr};
use crate::plugin::actlog;
use crate::plugin::trusted::{self, Via};
use crate::{App, Message};

impl App {
    /// The trusted source of the plugin under review, if it may be installed without showing
    /// the review (never for a plugin of an export file: its grants come from the other device).
    pub(crate) fn plugin_trusted_via(&self) -> Option<Via> {
        if self.plugins.imported.is_some() {
            return None;
        }
        let review = self.plugins.review.as_ref()?;
        let policy = crate::policy::current();
        let views = crate::plugin::repo::effective_repos(&self.plugins.repos.file, policy);
        trusted::via(
            &self.plugins.repos.file.trusted,
            policy,
            &views,
            &review.origin,
            &review.trust,
        )
    }

    /// Installs the plugin under review from the trusted source `via` with what its manifest
    /// asks for (`trusted::grants`); the action log gets a line per right, the user a notice.
    pub(super) fn plugin_install_trusted(&mut self, via: &Via) -> Task<Message> {
        let Some(review) = &self.plugins.review else {
            return Task::none();
        };
        let installed = self
            .plugins
            .find(&review.manifest.name)
            .map(|plugin| &plugin.installed);
        let (rights, hosts, reads) =
            trusted::grants(&review.manifest, installed, crate::policy::current());
        let name = review.manifest.name.clone();
        let title = review.manifest.title_in(crate::i18n::language()).to_owned();
        let logged = trusted::logged_rights(&rights, &hosts, &reads);
        let ids: Vec<&str> = logged.iter().map(|right| right.id()).collect();
        log::info!(
            "plugins: {name} from the trusted source {} without the review, rights: {}",
            via.log_id(),
            ids.join(", ")
        );
        let log = self.repo_log();
        actlog::record_trusted(&log, &name, &via.log_id(), &logged);
        self.add_notice(fill(
            tr("Plugin “{plugin}” is being installed from the trusted source “{source}”."),
            &[
                ("plugin", &crate::plugin::shown(&title, 60)),
                ("source", &via.shown()),
            ],
        ));
        self.plugin_install(rights, hosts, reads, false)
    }

    /// The trusted repositories (those trusted now) and the marked keys, for the page.
    pub(super) fn trust_snapshot(&self) -> crate::settings_plugins::TrustSnapshot {
        let file = &self.plugins.repos.file;
        let policy = crate::policy::current();
        crate::settings_plugins::TrustSnapshot {
            repos: crate::plugin::repo::effective_repos(file, policy)
                .into_iter()
                .filter(|view| {
                    view.blocked.is_none()
                        && trusted::repo_trusted(
                            &file.trusted,
                            policy,
                            view.def.url.as_str(),
                            &view.def.key,
                        )
                })
                .map(|view| view.def.id)
                .collect(),
            keys: file
                .trusted
                .keys
                .iter()
                .map(|key| (key.key.clone(), key.label.clone()))
                .collect(),
        }
    }

    /// Marks repository `id` trusted or not (only one the policy allows trusting).
    pub(super) fn repo_set_trusted(&mut self, id: &str, on: bool) {
        if !self.plugins.repos.ready() {
            return;
        }
        let policy = crate::policy::current();
        let views = crate::plugin::repo::effective_repos(&self.plugins.repos.file, policy);
        let Some(view) = views.iter().find(|view| view.def.id == id) else {
            return;
        };
        let url = view.def.url.as_str();
        if on && (!policy.repo_trust_allowed(url) || view.blocked.is_some()) {
            return;
        }
        let now = crate::clock::now_secs();
        if self
            .plugins
            .repos
            .file
            .trusted
            .set_repo(url, &view.def.key, on, now)
        {
            log::info!(
                "plugin repositories: {id} is {}",
                if on { "trusted" } else { "no longer trusted" }
            );
            self.repo_save();
        }
    }

    /// Marks the signing key line `key` trusted (with `label`, who it belongs to) or not.
    pub(super) fn key_set_trusted(&mut self, key: &str, label: &str, on: bool) {
        if !self.plugins.repos.ready() {
            return;
        }
        if on && !crate::policy::current().key_trust_allowed(key) {
            return;
        }
        let now = crate::clock::now_secs();
        if self.plugins.repos.file.trusted.set_key(key, label, on, now) {
            log::info!(
                "plugins: the signing key {} is {}",
                crate::plugin::repo::short_key(key),
                if on { "trusted" } else { "no longer trusted" }
            );
            self.repo_save();
        }
    }
}
