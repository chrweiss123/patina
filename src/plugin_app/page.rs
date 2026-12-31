// SPDX-License-Identifier: GPL-3.0-or-later
//! The Plugins page of the settings (see `settings_plugins`): what the application does for it.
//! Everything that touches files runs off the UI thread.

use std::io::Read as _;
use std::path::PathBuf;

use iced::Task;

use super::{Msg as PluginMsg, State};
use crate::i18n::{fill, tr};
use crate::plugin::archive::MAX_ARCHIVE;
use crate::plugin::install::{self, Review};
use crate::settings_plugins::{self, Listing, RepoData, RepoLocks, Request, Row, RowState};
use crate::settings_ui;
use crate::{App, Message};

/// What happens on the Plugins page after the user asked for something.
#[derive(Clone, Debug)]
pub(crate) enum Msg {
    /// A plugin file dropped on a window.
    Dropped(PathBuf),
    /// The file was read and checked.
    Inspected(Result<Box<Review>, String>),
    /// The plugin was installed (its id).
    Installed(Result<String, String>),
    /// A change of the folder was done (the text to show).
    Changed(Result<String, String>),
    /// The repositories were read or one was removed (with a warning, if any).
    Repos(Result<(RepoData, Option<String>), String>),
    /// A repository was added.
    RepoAdded(Result<RepoData, String>),
    /// The list of a repository was fetched and verified.
    RepoListed(Result<Listing, String>),
    /// A package of a repository was downloaded and checked against its entry: read for the
    /// review, or, from a trusted source, installed.
    Downloaded(Result<super::repos::Got, String>),
    /// A choice of a repository or a trusted key was changed (the repositories as they are now).
    RepoChanged(Result<crate::settings_plugins::RepoData, String>),
    /// The daily look found these newer plugins in the repositories.
    Daily(Vec<super::repos::Found>),
}

fn page(msg: Msg) -> Message {
    Message::Plugin(PluginMsg::Page(msg))
}

/// Reads a plugin file: no more than the archive limit.
fn read_file(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_ARCHIVE {
        return Err(tr("The file is too big for a plugin.").to_owned());
    }
    Ok(bytes)
}

fn now() -> u64 {
    u64::try_from(crate::plugin_app::view::unix_now()).unwrap_or(0)
}

impl App {
    /// A plugin file dropped on the window: the settings open on the Plugins page with its
    /// review. Other files are ignored.
    pub(crate) fn plugin_dropped(&mut self, file: PathBuf) -> Task<Message> {
        if !settings_plugins::is_plugin_file(&file) {
            return Task::none();
        }
        self.open_settings();
        let shown =
            self.settings_message(settings_ui::Message::Select(settings_ui::Category::Plugins));
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.show_list();
            dialog.plugins.set_path(&file);
        }
        Task::batch([shown, self.plugin_inspect(file)])
    }

    fn plugin_inspect(&mut self, file: PathBuf) -> Task<Message> {
        let Some(dir) = self.plugins.data_dir.clone() else {
            self.plugin_say(
                tr("Plugins cannot be installed: there is no data folder.").to_owned(),
                true,
            );
            return Task::none();
        };
        Task::perform(
            crate::updater::blocking(move || {
                let bytes = read_file(&file)?;
                install::inspect(&bytes, &dir)
                    .map(Box::new)
                    .map_err(|e| e.to_string())
            }),
            |result| {
                page(Msg::Inspected(
                    result.unwrap_or_else(|e| Err(e.to_string())),
                ))
            },
        )
    }

    fn plugin_say(&mut self, text: String, error: bool) {
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.note = Some((text, error));
        }
    }

    /// The answers to what the page asked for.
    pub(crate) fn plugin_page_message(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Dropped(path) => self.plugin_dropped(path),
            Msg::Inspected(Ok(review)) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.plugins.set_review(*review);
                    dialog.plugins.set_source(None);
                }
                Task::none()
            }
            Msg::Repos(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.plugins;
                    page.end_repo();
                    match result {
                        Ok((rows, warning)) => {
                            page.set_repos(rows);
                            page.repo_note = warning.map(|text| (text, true));
                        }
                        Err(why) => page.repo_say(why, true),
                    }
                }
                Task::none()
            }
            Msg::RepoAdded(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.plugins;
                    page.end_repo();
                    match result {
                        Ok(rows) => {
                            page.set_repos(rows);
                            page.repo_added();
                        }
                        Err(why) => page.repo_say(why, true),
                    }
                }
                Task::none()
            }
            Msg::RepoListed(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.plugins;
                    page.end_repo();
                    match result {
                        Ok(listing) => {
                            page.repo_note = None;
                            page.set_listing(listing);
                        }
                        Err(why) => page.repo_say(why, true),
                    }
                }
                Task::none()
            }
            Msg::Downloaded(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.plugins;
                    page.end_repo();
                    match result {
                        Ok(super::repos::Got::Review(review, name)) => {
                            page.repo_note = None;
                            page.set_review(*review);
                            page.set_source(Some(name));
                        }
                        Ok(super::repos::Got::Installed { id, via }) => {
                            page.close_review();
                            page.repo_say(
                                fill(
                                    tr("Installed “{plugin}” without the review: “{source}” is a source you trust. Its rights are under “Rights”."),
                                    &[("plugin", &id), ("source", &crate::plugin::shown(&via, 60))],
                                ),
                                false,
                            );
                            return self.plugin_relist();
                        }
                        Err(why) => page.repo_say(why, true),
                    }
                }
                Task::none()
            }
            Msg::RepoChanged(result) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    let page = &mut dialog.plugins;
                    page.end_repo();
                    match result {
                        Ok(data) => page.set_repos(data),
                        Err(why) => page.repo_say(why, true),
                    }
                }
                Task::none()
            }
            Msg::Daily(found) => {
                if !found.is_empty() {
                    let list = found
                        .iter()
                        .map(|f| {
                            format!(
                                "{} {}",
                                crate::plugin::shown(&f.plugin, 40),
                                crate::plugin::shown(&f.version, 20)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.add_notice(fill(
                        tr("Newer plugins are available: {list}. Open Settings → Plugins, fetch the list of the repository and look at the update."),
                        &[("list", &list)],
                    ));
                }
                Task::none()
            }
            Msg::Inspected(Err(reason)) => {
                self.plugin_say(reason, true);
                Task::none()
            }
            Msg::Installed(Ok(id)) => {
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.plugins.close_review();
                }
                self.plugin_say(fill(tr("Installed “{plugin}”."), &[("plugin", &id)]), false);
                // The key may have been trusted with it.
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.plugins.repos_loaded = false;
                }
                Task::batch([self.plugin_relist(), self.plugin_repos_load()])
            }
            Msg::Installed(Err(reason)) => {
                self.plugin_say(reason, true);
                Task::none()
            }
            Msg::Changed(result) => {
                match result {
                    Ok(text) if !text.is_empty() => self.plugin_say(text, false),
                    Ok(_) => {}
                    Err(reason) => self.plugin_say(reason, true),
                }
                self.plugin_relist()
            }
        }
    }

    fn plugin_relist(&mut self) -> Task<Message> {
        match self.plugins.data_dir.clone() {
            Some(dir) => self.plugin_listing(dir),
            None => Task::none(),
        }
    }

    /// Runs `work` for a repository request in the background (one at a time); `done` makes the
    /// answer a message. The policy is looked at again inside `work`.
    fn plugin_repo_job<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(std::path::PathBuf, &'static crate::policy::Policy) -> Result<T, String>
            + Send
            + 'static,
        done: fn(Result<T, String>) -> Msg,
    ) -> Task<Message> {
        let Some(path) = self.plugins.repos_file.clone() else {
            self.plugin_repo_say(
                tr("The repositories cannot be kept: there is no config folder.").to_owned(),
            );
            return Task::none();
        };
        let Some(dialog) = &mut self.settings_dialog else {
            return Task::none();
        };
        if !dialog.plugins.begin_repo() {
            return Task::none();
        }
        let policy = crate::policy::current();
        Task::perform(
            crate::updater::blocking(move || work(path, policy)),
            move |result| page(done(result.unwrap_or_else(Err))),
        )
    }

    fn plugin_repo_say(&mut self, text: String) {
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.repo_say(text, true);
        }
    }

    /// The repositories are read when the Plugins page is first shown (nothing is fetched).
    pub(crate) fn plugin_repos_load(&mut self) -> Task<Message> {
        if !self.plugin_page_shown() {
            return Task::none();
        }
        let Some(dialog) = &mut self.settings_dialog else {
            return Task::none();
        };
        if dialog.plugins.repos_loaded || !dialog.plugins.begin_repo() {
            return Task::none();
        }
        let path = self.plugins.repos_file.clone();
        let policy = crate::policy::current();
        Task::perform(
            crate::updater::blocking(move || super::repos::load(path.as_deref(), policy)),
            |result| page(Msg::Repos(result)),
        )
    }

    /// A request about the repositories (see `settings_plugins::Request`).
    fn plugin_repo_request(&mut self, request: Request) -> Task<Message> {
        match request {
            Request::RepoAdd { name, url, key } => self.plugin_repo_job(
                move |path, policy| super::repos::add(&path, policy, &name, &url, &key, now()),
                Msg::RepoAdded,
            ),
            Request::RepoRemove(id) => self.plugin_repo_job(
                move |path, policy| {
                    super::repos::remove(&path, policy, &id).map(|rows| (rows, None))
                },
                Msg::Repos,
            ),
            Request::RepoFlag { id, flag, on } => self.plugin_repo_job(
                move |path, policy| super::repos::set_flag(&path, policy, &id, flag, on, now()),
                Msg::RepoChanged,
            ),
            Request::KeyForget(key) => self.plugin_repo_job(
                move |path, policy| super::repos::forget_key(&path, policy, &key),
                Msg::RepoChanged,
            ),
            Request::RepoFetch(id) => {
                let net = self.plugins.net();
                self.plugin_repo_job(
                    move |path, policy| super::repos::fetch_list(&*net, &path, policy, &id),
                    Msg::RepoListed,
                )
            }
            Request::RepoGet { repo, plugin } => {
                let Some(dir) = self.plugins.data_dir.clone() else {
                    self.plugin_repo_say(
                        tr("Plugins cannot be installed: there is no data folder.").to_owned(),
                    );
                    return Task::none();
                };
                let entry = self
                    .settings_dialog
                    .as_ref()
                    .and_then(|d| d.plugins.entry(&repo, &plugin).cloned());
                let Some(entry) = entry else {
                    return Task::none();
                };
                let net = self.plugins.net();
                self.plugin_repo_job(
                    move |path, policy| {
                        super::repos::fetch_package(
                            &*net,
                            &path,
                            policy,
                            &repo,
                            &entry,
                            &dir,
                            now(),
                        )
                    },
                    Msg::Downloaded,
                )
            }
            _ => Task::none(),
        }
    }

    /// The daily look at the repositories the user chose it for (see `repos::daily_check`):
    /// the one contact without a click. Nothing happens for a repository without that choice,
    /// when plugins are off or in safe mode, or when the policy holds the repositories off.
    pub(crate) fn plugin_daily_check(&mut self) -> Task<Message> {
        let policy = crate::policy::current();
        let Some(path) = self.plugins.repos_file.clone() else {
            return Task::none();
        };
        if self.plugins.safe_mode || self.plugins.off || !policy.repos_allowed() {
            return Task::none();
        }
        let installed = self
            .plugins
            .list
            .iter()
            .map(|p| {
                let m = &p.installed.package.manifest;
                (m.id.clone(), m.version.clone())
            })
            .collect();
        let net = self.plugins.net();
        Task::perform(
            crate::updater::blocking(move || {
                super::repos::daily_check(&*net, &path, policy, &installed, now())
            }),
            |found| page(Msg::Daily(found.unwrap_or_default())),
        )
    }

    /// What the page asked for.
    pub(crate) fn plugin_request(&mut self, request: Request) -> Task<Message> {
        if matches!(
            request,
            Request::RepoAdd { .. }
                | Request::RepoRemove(_)
                | Request::RepoFlag { .. }
                | Request::KeyForget(_)
                | Request::RepoFetch(_)
                | Request::RepoGet { .. }
        ) {
            return self.plugin_repo_request(request);
        }
        let Some(dir) = self.plugins.data_dir.clone() else {
            return Task::none();
        };
        match request {
            Request::Inspect(path) => self.plugin_inspect(path),
            Request::Install {
                granted,
                targets,
                accept,
                trust_key,
            } => {
                let Some(review) = self
                    .settings_dialog
                    .as_ref()
                    .and_then(|d| d.plugins.review())
                    .cloned()
                else {
                    return Task::none();
                };
                let repos_file = self.plugins.repos_file.clone();
                let secrets = self.plugins.secrets();
                let forget = install::token_slots_to_forget(&review);
                Task::perform(
                    crate::updater::blocking(move || {
                        // A token saved for an earlier plugin of this name never reaches a
                        // package nobody vouches for; if it cannot be removed, nothing is installed.
                        for slot in &forget {
                            match secrets.delete(slot) {
                                Ok(()) | Err(crate::plugin::secret::SecretError::Unavailable) => {}
                                Err(e) => return Err(e.message()),
                            }
                        }
                        let installed = install::commit(
                            &review,
                            Some(&granted),
                            Some(&targets),
                            accept,
                            &dir,
                            now(),
                        )
                        .map_err(|e| e.to_string())?;
                        // Trusting the key is asked for in the review; it counts only once the
                        // install worked, and the policy decides again.
                        if let (true, Some(file), Some(key)) =
                            (trust_key, repos_file.as_deref(), review.trust.key())
                        {
                            let label = review.package.manifest.authors.join(", ");
                            let _ = super::repos::trust_key(
                                file,
                                crate::policy::current(),
                                key,
                                &label,
                                now(),
                            );
                        }
                        Ok(installed.id().to_owned())
                    }),
                    |result| {
                        page(Msg::Installed(
                            result.unwrap_or_else(|e| Err(e.to_string())),
                        ))
                    },
                )
            }
            Request::Press(key) => self.plugin_button(&key),
            Request::SetEnabled(id, on) => Task::perform(
                crate::updater::blocking(move || {
                    install::set_enabled(&dir, &id, on).map(|()| String::new())
                }),
                |result| page(Msg::Changed(result.unwrap_or_else(|e| Err(e.to_string())))),
            ),
            Request::SetConsent {
                id,
                granted,
                targets,
            } => Task::perform(
                crate::updater::blocking(move || {
                    install::set_consent(&dir, &id, &granted, &targets)
                        .map(|_| String::new())
                        .map_err(|e| e.to_string())
                }),
                |result| page(Msg::Changed(result.unwrap_or_else(|e| Err(e.to_string())))),
            ),
            Request::Remove(id) => {
                // Stopped first: its store is flushed and its timers end before the files go.
                self.plugins.stop(&id);
                self.plugin_drop_gone_views();
                let secrets = self.plugins.secrets();
                let keys = self.plugins.find(&id).map(|p| {
                    let m = &p.installed.package.manifest;
                    m.settings
                        .iter()
                        .flat_map(|s| &s.items)
                        .filter(|i| crate::plugin::values::is_secret(i))
                        .map(|i| crate::plugin::secret::slot(&m.id, Some(&i.key)))
                        .collect::<Vec<_>>()
                });
                Task::perform(
                    crate::updater::blocking(move || {
                        for slot in keys.into_iter().flatten() {
                            let _ = secrets.delete(&slot);
                        }
                        let _ = crate::plugin::store::remove(&dir, &id);
                        let _ = crate::plugin::values::remove(&dir, &id);
                        install::remove(&dir, &id)
                            .map(|()| tr("The plugin was removed.").to_owned())
                            .map_err(|e| e.to_string())
                    }),
                    |result| page(Msg::Changed(result.unwrap_or_else(|e| Err(e.to_string())))),
                )
            }
            Request::OpenDocs => {
                self.open_link(settings_plugins::DOCS_URL);
                Task::none()
            }
            Request::RepoAdd { .. }
            | Request::RepoRemove(_)
            | Request::RepoFlag { .. }
            | Request::KeyForget(_)
            | Request::RepoFetch(_)
            | Request::RepoGet { .. } => Task::none(),
        }
    }

    /// The texts of the settings pages of the running plugins, by the ids the schema uses.
    pub(crate) fn plugin_settings_texts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for section in &self.plugins.active.settings {
            let Some(plugin) = section.owner.as_str().strip_prefix("plugin.") else {
                continue;
            };
            let mut ids = vec![section.value.title.as_str().to_owned()];
            for item in &section.value.items {
                ids.push(item.title.as_str().to_owned());
                if let Some(help) = &item.help {
                    ids.push(help.as_str().to_owned());
                }
                match &item.kind {
                    patina_settings::Kind::Choice(choices) => {
                        ids.extend(choices.iter().map(|c| c.title.as_str().to_owned()));
                    }
                    patina_settings::Kind::Button(Some(label)) => {
                        ids.push(label.as_str().to_owned());
                    }
                    _ => {}
                }
            }
            for id in ids {
                let local = id.strip_prefix(&format!("{plugin}.")).unwrap_or(&id);
                out.push((id.clone(), self.plugins.text(plugin, local)));
            }
        }
        out
    }

    /// The saved values of the settings of the running plugins, by the keys of the schema.
    /// (A secret is never shown again.)
    fn plugin_settings_values(&self) -> Vec<(String, patina_settings::Value)> {
        let mut out = Vec::new();
        for plugin in self.plugins.list.iter().filter(|p| p.running()) {
            let Some(api) = &plugin.api else { continue };
            let m = &plugin.installed.package.manifest;
            for item in m.settings.iter().flat_map(|s| &s.items) {
                if crate::plugin::values::is_secret(item) {
                    continue;
                }
                let Some(value) = api.setting(&item.key) else {
                    continue;
                };
                out.push((
                    super::global(&patina_ids::PluginId(m.id.clone()), &item.key),
                    match value {
                        crate::plugin::manifest::SettingValue::Flag(b) => {
                            patina_settings::Value::Bool(b)
                        }
                        crate::plugin::manifest::SettingValue::Integer(n) => {
                            patina_settings::Value::Int(n)
                        }
                        crate::plugin::manifest::SettingValue::Number(n) => {
                            patina_settings::Value::Float(n)
                        }
                        crate::plugin::manifest::SettingValue::Text(t) => {
                            patina_settings::Value::Text(t)
                        }
                    },
                ));
            }
        }
        out
    }

    /// The user changed settings of plugins on the settings page: each goes to the plugin it
    /// belongs to, is saved (a secret goes to the keyring), and the plugin is told.
    pub(crate) fn plugin_setting_changes(
        &mut self,
        changes: Vec<(String, patina_settings::Value)>,
    ) -> Task<Message> {
        use crate::plugin::manifest::SettingValue;
        let mut calls = Vec::new();
        let mut tasks = Vec::new();
        for (key, value) in changes {
            let Some((plugin, local)) = key
                .strip_prefix("plugin.")
                .and_then(|rest| rest.split_once('.'))
            else {
                continue;
            };
            let Some(p) = self.plugins.find(plugin).filter(|p| p.running()) else {
                continue;
            };
            let Some(api) = p.api.clone() else { continue };
            let item = p
                .installed
                .package
                .manifest
                .settings
                .iter()
                .flat_map(|s| &s.items)
                .find(|i| i.key == local)
                .cloned();
            let Some(item) = item else { continue };
            if crate::plugin::values::is_secret(&item) {
                // Typed once, kept in the keyring, forgotten here at once.
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.extra_values.remove(&key);
                }
                let patina_settings::Value::Text(text) = value else {
                    continue;
                };
                let Some(token) = crate::plugin::secret::Token::new(&text) else {
                    self.show_toast(tr("This is not a valid token.").to_owned());
                    continue;
                };
                let secrets = self.plugins.secrets();
                let slot = crate::plugin::secret::slot(plugin, Some(local));
                let attr = crate::plugin::secret::key_attr(p.installed.package.signer.as_deref());
                let label = format!("Patina plugin {plugin}");
                tasks.push(Task::perform(
                    crate::updater::blocking(move || {
                        secrets.set(&slot, &attr, &label, &token).is_ok()
                    }),
                    |stored| {
                        Message::Plugin(PluginMsg::Page(Msg::Changed(match stored {
                            Ok(true) => Ok(tr("The token was saved in the keyring.").to_owned()),
                            _ => Err(tr("The token could not be saved in the keyring.").to_owned()),
                        })))
                    },
                ));
                continue;
            }
            let new = match value {
                patina_settings::Value::Bool(b) => SettingValue::Flag(b),
                patina_settings::Value::Int(n) => SettingValue::Integer(n),
                patina_settings::Value::Float(n) => SettingValue::Number(n),
                patina_settings::Value::Text(t) => SettingValue::Text(t),
                _ => continue,
            };
            match api.set_setting(local, new) {
                Ok(true) => {
                    if matches!(
                        item.kind,
                        crate::plugin::manifest::SettingKind::NetTarget(_)
                    ) {
                        self.plugins.refresh_net_targets(plugin);
                    }
                    // A flag that switches contributions on or off (`[docks.enabled_by]`).
                    if self
                        .plugins
                        .find(plugin)
                        .is_some_and(|p| !p.installed.package.manifest.docks.enabled_by.is_empty())
                    {
                        self.plugins.rebuild();
                    }
                    if let Some(saved) = api.setting(local) {
                        calls.push((
                            patina_ids::PluginId(plugin.to_owned()),
                            patina_plugin_host::Call::SettingsChanged {
                                key: local.to_owned(),
                                value: super::api::value_in(saved),
                            },
                            super::Why::Event,
                        ));
                    }
                }
                Ok(false) => {}
                Err(why) => self.show_toast(why),
            }
        }
        tasks.push(self.plugin_calls(calls));
        Task::batch(tasks)
    }

    /// The user pressed a button on a plugin's page: it runs the command the manifest names, as
    /// if the user had chosen it from the palette (the same checks and limits).
    fn plugin_button(&mut self, key: &str) -> Task<Message> {
        match self.button_command(key) {
            Some((plugin, command)) => self.run_plugin_command(&plugin, &command),
            None => Task::none(),
        }
    }

    /// The plugin and the command of the button with this key of the schema.
    pub(crate) fn button_command(&self, key: &str) -> Option<(String, String)> {
        let (plugin, local) = key
            .strip_prefix("plugin.")
            .and_then(|rest| rest.split_once('.'))?;
        let p = self.plugins.find(plugin).filter(|p| p.running())?;
        p.installed
            .package
            .manifest
            .settings
            .iter()
            .flat_map(|s| &s.items)
            .find_map(|i| match &i.kind {
                crate::plugin::manifest::SettingKind::Button { command, .. } if i.key == local => {
                    Some((plugin.to_owned(), command.clone()))
                }
                _ => None,
            })
    }

    /// Whether the settings dialog is open on the Plugins page.
    pub(crate) fn plugin_page_shown(&self) -> bool {
        self.settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.category == settings_ui::Category::Plugins)
    }

    /// What the Plugins page shows, if the settings dialog is open on it.
    pub(crate) fn plugin_page_refresh(&mut self) {
        if !self.plugin_page_shown() {
            return;
        }
        let rows = self.plugin_rows();
        let problems = self.plugins.problems.clone();
        let rebuild = self.plugins.page_seen != self.plugins.generation;
        let (texts, values) = if rebuild {
            (self.plugin_settings_texts(), self.plugin_settings_values())
        } else {
            (Vec::new(), Vec::new())
        };
        let policy = crate::policy::current();
        let locks = RepoLocks {
            repos: policy.locked(crate::policy::Locked::Repos),
            user: policy.locked(crate::policy::Locked::UserRepos),
            trust_locked: policy.locked(crate::policy::Locked::TrustedSources),
        };
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.plugins.rows = rows;
            dialog.plugins.problems = problems;
            dialog.plugins.locks = locks;
            if rebuild {
                // The pages of the modules and those of the plugins, in one schema.
                let (mut active, mut all_texts, set) = (
                    self.modules.active(),
                    Vec::<(String, String)>::new(),
                    self.modules.set(),
                );
                all_texts.extend(self.modules.setting_texts(&active));
                active
                    .settings
                    .extend(self.plugins.active.settings.iter().cloned());
                all_texts.extend(texts);
                for error in dialog.set_active(&active, &all_texts, &self.settings, &set) {
                    log::warn!("plugin settings: {error:?}");
                }
                for (key, value) in values {
                    dialog.extra_values.insert(key, value);
                }
                self.plugins.page_seen = self.plugins.generation;
            }
        }
    }

    /// The plugins as the settings page shows them.
    fn plugin_rows(&self) -> Vec<Row> {
        self.plugins
            .list
            .iter()
            .map(|plugin| {
                let m = &plugin.installed.package.manifest;
                let consent = &plugin.installed.consent;
                Row {
                    name: m.id.clone(),
                    title: crate::plugin::shown(&m.name, 60),
                    version: m.version.clone(),
                    author: crate::plugin::shown(&m.authors.join(", "), 80),
                    description: crate::plugin::shown(&m.description, 200),
                    key: plugin.installed.package.signer.clone(),
                    enabled: consent.enabled,
                    state: match &plugin.state {
                        State::Off => RowState::Off,
                        State::Loading => RowState::Loading,
                        State::Running => RowState::Running,
                        State::Failed(why) => RowState::Failed(crate::plugin::shown(why, 200)),
                    },
                    asked: m
                        .rights
                        .iter()
                        .map(|r| (r.id.clone(), r.why.clone()))
                        .collect(),
                    granted: consent.granted.clone(),
                    targets: m.consent_targets(),
                    approved: consent.targets.clone(),
                }
            })
            .collect()
    }

    /// The switch "Plugins" changed: everything stops, or the enabled plugins start again.
    pub(crate) fn sync_plugins_setting(&mut self) -> Task<Message> {
        let on = self.settings.plugins.enabled;
        if self.plugins.off != on {
            return Task::none();
        }
        self.plugins.off = !on;
        if on {
            self.plugin_start_enabled()
        } else {
            let ids: Vec<String> = self
                .plugins
                .list
                .iter()
                .map(|p| p.id().to_owned())
                .collect();
            for id in ids {
                self.plugins.stop(&id);
            }
            self.plugin_drop_gone_views();
            Task::none()
        }
    }
}
