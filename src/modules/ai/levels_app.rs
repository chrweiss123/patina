// SPDX-License-Identifier: GPL-3.0-or-later
//! The application's side of the classification levels (see `levels.rs`): the rules as they
//! count now, the level of a pane and of what a request sends, a pane's own level, and the
//! settings page's part.

use iced::widget::{column, pick_list};
use iced::{Element, Length};

use super::chat_app::{self, State};
use super::levels::{Kind, Rules, Settings};
use crate::modules::case::evidence::redact::{self, Category};
use crate::overlay;
use crate::session::PaneId;
use crate::theme::dim;
use crate::{App, Message};

/// A level in the panel's list (`None`: the pane has no level of its own).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice {
    rank: Option<usize>,
    label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The list draws its own text, not a widget of `present_view`.
        f.write_str(&crate::present_view::shown(&self.label))
    }
}

impl App {
    /// The classification rules as they count now (the policy's keys over the settings),
    /// without what redaction looks for by name.
    pub(crate) fn ai_level_rules(&self) -> Rules {
        Rules::new(&self.ai.levels, &crate::policy::current().ai)
    }

    /// The rules for a request: redaction also gets the own patterns of the evidence log and
    /// the host and user names Patina knows (as presentation mode masks them).
    pub(crate) fn ai_rules(&self) -> Rules {
        let mut rules = self.ai_level_rules();
        if let Some(options) = &mut rules.redact {
            if options.categories.contains(&Category::Custom) {
                options.custom = redact::compile_custom(&self.settings.recording.redact_patterns).0;
            }
            let (hosts, users) = self.present_names();
            options.known_hosts = hosts;
            options.known_users = users;
        }
        rules
    }

    /// The level of pane `id`: the highest of its own, its hosts', the saved broadcast
    /// selections it belongs to and the active workspace's. `None`: none of them has a level
    /// (unclassified), or levels are off.
    pub(crate) fn ai_pane_rank(&self, rules: &Rules, id: PaneId) -> Option<usize> {
        if !rules.on() {
            return None;
        }
        let settings = &self.ai.levels;
        let mut levels: Vec<&str> = Vec::new();
        levels.extend(self.ai.pane_levels.get(&id).map(String::as_str));
        if let Some((_, tab, pane)) = self
            .panes_in_display_order()
            .find(|(_, _, pane)| pane.id == id)
        {
            let facts = self.pane_facts(tab, pane);
            levels.extend(
                facts
                    .hosts
                    .iter()
                    .filter_map(|host| settings.level(Kind::Host, host)),
            );
            let one = [(id, facts)];
            for selection in &self.selections.list {
                if let Some(level) = settings.level(Kind::Group, &selection.name) {
                    if !crate::modules::broadcast::saved::resolve(selection, &one)
                        .panes
                        .is_empty()
                    {
                        levels.push(level);
                    }
                }
            }
        }
        if let Some(space) = self.active_workspace() {
            levels.extend(settings.level(Kind::Workspace, &space.name));
        }
        rules.max_rank(levels)
    }

    /// The level of what comes from `panes` and of earlier texts of level `earlier` (a level
    /// name each; `None`: unclassified): the highest of them, or `None` (unclassified, which
    /// the gate counts as the highest) when one of them has none. `None` while levels are off.
    pub(crate) fn ai_level_of_panes<'a>(
        &self,
        rules: &Rules,
        panes: &[PaneId],
        earlier: impl IntoIterator<Item = Option<&'a str>>,
    ) -> Option<String> {
        let mut highest = 0;
        for pane in panes {
            highest = highest.max(self.ai_pane_rank(rules, *pane)?);
        }
        for level in earlier {
            highest = highest.max(rules.rank(level?)?);
        }
        rules.on().then(|| rules.name(highest))
    }

    /// While levels are on: the level the indicator of `pane` shows (upper case; unclassified
    /// shows the highest).
    pub(crate) fn ai_indicator_level(&self, pane: PaneId) -> Option<String> {
        let rules = self.ai_level_rules();
        rules.on().then(|| {
            let rank = self
                .ai_pane_rank(&rules, pane)
                .unwrap_or_else(|| rules.highest());
            rules.name(rank).to_uppercase()
        })
    }

    /// Gives pane `pane` its own level (`rank` among the names; `None`: none), until Patina ends.
    pub(crate) fn ai_set_pane_level(&mut self, pane: PaneId, rank: Option<usize>) {
        let rules = self.ai_level_rules();
        match rank.filter(|rank| *rank <= rules.highest()) {
            Some(rank) if rules.on() => {
                self.ai.pane_levels.insert(pane, rules.name(rank));
            }
            _ => {
                self.ai.pane_levels.remove(&pane);
            }
        }
    }

    /// The panel's row "AI level for this pane" (only while levels are on): the pane chosen in
    /// its context menu, else the focused one.
    pub(crate) fn ai_level_row<'a>(&'a self, state: &'a State) -> Option<Element<'a, Message>> {
        let rules = self.ai_level_rules();
        let names = rules.names.clone()?;
        let pane = state
            .level_pane
            .filter(|id| self.pane_by_id(*id).is_some())
            .unwrap_or_else(|| self.focused().id);
        let highest = rules.name(rules.highest());
        let mut choices = vec![Choice {
            rank: None,
            label: crate::modules::ai::t("no-own-level").to_owned(),
        }];
        choices.extend(names.into_iter().enumerate().map(|(rank, label)| Choice {
            rank: Some(rank),
            label,
        }));
        let own = self
            .ai
            .pane_levels
            .get(&pane)
            .and_then(|level| rules.rank(level));
        let selected = choices.iter().find(|choice| choice.rank == own).cloned();
        let counts = match self.ai_pane_rank(&rules, pane) {
            Some(rank) => {
                crate::modules::ai::ta("this-pane-counts-as-level", &[("level", &rules.name(rank))])
            }
            None => crate::modules::ai::ta(
                "this-pane-is-unclassified-and-counts-as-level",
                &[("level", &highest)],
            ),
        };
        let list = pick_list(choices, selected, move |choice: Choice| {
            Message::Sidebar(crate::sidebar::Msg::Ai(chat_app::Msg::PaneLevel(
                pane,
                choice.rank,
            )))
        })
        .text_size(dim::font_small())
        .width(Length::Fill);
        Some(
            column![
                overlay::hint(crate::modules::ai::t("ai-level-for-this-pane")),
                list,
                overlay::hint(counts)
            ]
            .spacing(dim::space_xxs())
            .into(),
        )
    }

    // ---------------------------------------------------------------------------------------
    // The settings page
    // ---------------------------------------------------------------------------------------

    /// The classification part of what the settings page shows.
    pub(crate) fn ai_levels_page_data(&self) -> crate::modules::ai::settings_levels::Data {
        crate::modules::ai::settings_levels::Data {
            settings: self.ai.levels.clone(),
            policy: crate::policy::current().ai.clone(),
            workspaces: self
                .settings
                .workspaces
                .list
                .iter()
                .map(|space| space.name.clone())
                .collect(),
            groups: self
                .selections
                .list
                .iter()
                .map(|selection| selection.name.clone())
                .collect(),
        }
    }

    /// Keeps `settings` and writes `ai-levels.toml` (a notice on the page when it cannot).
    pub(crate) fn ai_set_levels(&mut self, settings: Settings) {
        self.ai.levels = settings;
        let Some(path) = self.ai.levels_path.clone() else {
            return;
        };
        if let Err(error) = super::levels::save(&path, &self.ai.levels) {
            self.ai.notice = Some(crate::modules::ai::ta(
                "the-classification-levels-could-not-be-saved",
                &[("error", &error.to_string())],
            ));
        }
    }

    /// A provider was deleted: its level goes too (a new provider may get its id).
    pub(crate) fn ai_forget_provider_level(&mut self, id: &str) {
        let mut settings = self.ai.levels.clone();
        if settings.level(Kind::Provider, id).is_some() {
            settings.set(Kind::Provider, id, None);
            self.ai_set_levels(settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_level_list_shows_its_entries_masked_in_presentation_mode() {
        let masker = crate::present::Masker::new(
            &crate::modules::case::evidence::redact::Category::ALL,
            &[],
            Vec::new(),
            Vec::new(),
        );
        crate::present_view::set(Some(std::rc::Rc::new(masker)));
        let choice = Choice {
            rank: Some(1),
            label: "Internal (10.1.2.3)".into(),
        };
        let shown = choice.to_string();
        crate::present_view::set(None);
        assert!(!shown.contains("10.1.2.3"), "{shown}");
    }
}
