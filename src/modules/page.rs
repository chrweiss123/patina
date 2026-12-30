// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Modules" page of the settings window: one row per module with its name, a short help, the
//! switch, what it needs and what it adds. Switching off a module that others need asks first and
//! names them. The page only shows and asks; `App::switch_module` switches.

use iced::widget::column;
use iced::Element;
use patina_modules::Kind;

use super::ModulesApp;
use crate::i18n::{fill, language, tr, Lang};
use crate::settings_pages::{confirm_row, muted, page, section, setting, switch_with};
use crate::settings_ui::Message;
use crate::theme::dim;

/// A text in both languages, the shown one picked when the page is drawn.
type Texts = [String; 2];

fn shown(texts: &Texts) -> String {
    texts[usize::from(language() == Lang::De)].clone()
}

/// One module as the page lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: Texts,
    pub summary: Texts,
    pub adds: Texts,
    pub on: bool,
    pub plugin: bool,
    /// The modules it needs, with whether each is on.
    pub needs: Vec<(Texts, bool)>,
    /// The modules that are on and need it: they go off with it.
    pub dependants: Vec<Texts>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The switch of a module was flipped.
    Switch(String, bool),
    /// "Switch off" of the question was pressed.
    Confirm,
    Cancel,
}

/// What the application does for the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Switch { id: String, on: bool },
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub rows: Vec<Row>,
    /// The module whose switching off waits for the answer.
    pub asking: Option<String>,
}

impl State {
    /// Reads the rows from the modules (after any change).
    pub fn refresh(&mut self, modules: &ModulesApp) {
        let both = |f: &dyn Fn(Lang) -> String| [f(Lang::En), f(Lang::De)];
        let title_of = |id: &patina_ids::ModuleId| {
            both(&|lang| match modules.registry().manifest(id) {
                Some(m) => modules.text(lang, id, &m.title),
                None => id.as_str().to_owned(),
            })
        };
        self.rows = modules
            .registry()
            .modules()
            .map(|m| Row {
                id: m.id.as_str().to_owned(),
                title: both(&|lang| modules.text(lang, &m.id, &m.title)),
                summary: both(&|lang| modules.text(lang, &m.id, &m.summary)),
                adds: both(&|lang| {
                    modules.text(lang, &m.id, &patina_ids::MsgRef::new("module-adds"))
                }),
                on: modules.registry().is_enabled(&m.id),
                plugin: m.kind == Kind::Plugin,
                needs: m
                    .needs
                    .iter()
                    .map(|n| (title_of(n), modules.registry().is_enabled(n)))
                    .collect(),
                dependants: modules
                    .dependants(m.id.as_str())
                    .iter()
                    .map(&title_of)
                    .collect(),
            })
            .collect();
        if self
            .asking
            .as_ref()
            .is_some_and(|id| !self.rows.iter().any(|r| &r.id == id && r.on))
        {
            self.asking = None;
        }
    }

    pub fn update(&mut self, msg: Msg) -> Option<Request> {
        match msg {
            Msg::Switch(id, false)
                if self
                    .rows
                    .iter()
                    .any(|r| r.id == id && r.on && !r.dependants.is_empty()) =>
            {
                self.asking = Some(id);
                None
            }
            Msg::Switch(id, on) => {
                self.asking = None;
                Some(Request::Switch { id, on })
            }
            Msg::Confirm => self
                .asking
                .take()
                .map(|id| Request::Switch { id, on: false }),
            Msg::Cancel => {
                self.asking = None;
                None
            }
        }
    }

    pub fn view<'a>(&'a self) -> Element<'a, Message> {
        let mut sections = vec![section(
            None,
            vec![muted(
                tr("A module that is off adds nothing: no menu entries, palette entries, shortcuts, settings or bars, and its background work stops. What it stored stays, so switching it on again brings everything back.")
                    .to_owned(),
            )],
        )];
        for (plugin, title) in [(false, "Built-in modules"), (true, "Plugins")] {
            let rows: Vec<Element<'a, Message>> = self
                .rows
                .iter()
                .filter(|r| r.plugin == plugin)
                .map(|r| self.row_view(r))
                .collect();
            if !rows.is_empty() {
                sections.push(section(Some(tr(title)), rows));
            }
        }
        page(sections)
    }

    fn row_view<'a>(&'a self, row: &'a Row) -> Element<'a, Message> {
        let id = row.id.clone();
        let control = switch_with(row.on, move |on| {
            Message::Modules(Msg::Switch(id.clone(), on))
        });
        let mut block = column![setting(
            shown(&row.title),
            Some(shown(&row.summary)),
            control
        )]
        .spacing(dim::space_xxs());
        let list = |texts: &mut dyn Iterator<Item = String>| texts.collect::<Vec<_>>().join(", ");
        if !row.needs.is_empty() {
            let names = list(&mut row.needs.iter().map(|(t, _)| shown(t)));
            let off = list(
                &mut row
                    .needs
                    .iter()
                    .filter(|(_, on)| !on)
                    .map(|(t, _)| shown(t)),
            );
            let mut text = fill(tr("Needs: {list}."), &[("list", &names)]);
            if !row.on && !off.is_empty() {
                text.push(' ');
                text.push_str(&fill(tr("Switch on first: {list}."), &[("list", &off)]));
            }
            block = block.push(muted(text));
        }
        let adds = shown(&row.adds);
        if !adds.is_empty() && adds != "module-adds" {
            block = block.push(muted(fill(tr("Adds: {list}"), &[("list", &adds)])));
        }
        if self.asking.as_deref() == Some(row.id.as_str()) {
            let names = list(&mut row.dependants.iter().map(shown));
            let question = fill(
                tr("Switching off “{name}” also switches off: {list}."),
                &[("name", &shown(&row.title)), ("list", &names)],
            );
            block = block.push(confirm_row(
                &question,
                Message::Modules(Msg::Cancel),
                tr("Switch off"),
                Message::Modules(Msg::Confirm),
            ));
        }
        block.into()
    }
}
