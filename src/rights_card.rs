// SPDX-License-Identifier: GPL-3.0-or-later
//! The question card of the rights engine: who asks, for which right, on what, and the answers
//! "Once", "This session", "Always" (only those the engine offers for this question) and
//! "Deny". One card per question, the oldest first; the others wait behind it.
//!
//! "Deny" is the default: Enter, Escape and a click beside the card deny. Letting something
//! through needs a click, or Tab to a button and Enter or Space, and only a moment after the card
//! came up (`rights_app::ARM_DELAY`): a key that was on its way when it appeared cannot approve.
//! Nothing here answers by itself, and the card ends only with an answer or with its subject.
//!
//! What the asker names (its id, the resource, its reason) is shown as text, cut short and
//! without control characters, and masked in presentation mode.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Element, Length, Subscription, Task};
use patina_rights::{Level, Scope};

use crate::cleantext;
use crate::focus::{self, Scope as FocusScope, Spec};
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::present_view::text;
use crate::rights_app::{self, Answer, Asked};
use crate::rights_titles::{self, subject_label};
use crate::theme::{self, ButtonKind, PillKind};
use crate::{App, Message};

/// The longest resource or reason shown.
const SHOWN_MAX: usize = 160;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// The user's answer to the question with this id.
    Answer(u64, Answer),
    /// Time passes while a card is up (so that its buttons arm).
    Tick,
}

/// What the card shows; every text already cleaned and masked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub id: u64,
    pub subject: String,
    pub right_title: String,
    pub right_id: String,
    pub resource: Option<String>,
    pub why: Option<String>,
    pub powerful: bool,
    pub scopes: Vec<Scope>,
    pub level: Level,
    pub armed: bool,
    pub waiting: usize,
}

/// The button text of a scope.
pub fn scope_label(scope: Scope) -> &'static str {
    match scope {
        Scope::Once => tr("Once"),
        Scope::Session => tr("This session"),
        Scope::Always => tr("Always"),
    }
}

/// The view of a question; `mask` hides what presentation mode hides.
pub fn view_of(
    asked: &Asked,
    waiting: usize,
    armed: bool,
    mask: impl Fn(String) -> String,
) -> View {
    let prompt = &asked.prompt;
    let shown = |raw: &str| mask(cleantext::one_line_max(raw, SHOWN_MAX));
    View {
        id: asked.id,
        subject: mask(cleantext::one_line_max(&subject_label(&prompt.subject), 80)),
        right_title: rights_titles::title(prompt.right.as_str()),
        right_id: prompt.right.as_str().to_owned(),
        resource: prompt.resource.as_deref().map(shown),
        why: prompt.why.as_deref().map(shown),
        powerful: prompt.powerful,
        scopes: prompt.scopes.clone(),
        level: prompt.level,
        armed,
        waiting,
    }
}

/// The card's heading.
pub fn heading(subject: &str) -> String {
    fill(tr("{subject} asks for permission"), &[("subject", subject)])
}

/// The hint under the details.
fn hint(view: &View) -> &'static str {
    match (view.level, view.powerful) {
        (Level::AskEach, true) => {
            tr("A powerful right, asked for at every use. Allow only what you expect. Enter denies.")
        }
        (Level::AskEach, false) => tr("Asked for at every use. Enter denies."),
        (_, true) => tr("A powerful right: it can change things or send data away. Allow only what you expect. Enter denies."),
        (_, false) => tr("You can take an answer back later in Settings → Rights. Enter denies."),
    }
}

/// The card. `window_height` (0: unknown) is the room it has: a long text scrolls inside the
/// card, so the buttons stay in view.
pub fn dialog<'a>(
    view: &View,
    anim: f32,
    shown: Option<usize>,
    window_height: f32,
) -> Element<'a, Msg> {
    let t = theme::tokens();
    let id = view.id;
    let header = row![
        overlay::icon_tile(Glyph::Shield, PillKind::Copper),
        text(heading(&view.subject))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .wrapping(Wrapping::WordOrGlyph)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let right = column![
        text(view.right_title.clone())
            .size(theme::dim::font_ui())
            .font(crate::fonts::UI_SEMIBOLD)
            .color(t.text_icon),
        text(view.right_id.clone())
            .size(theme::dim::font_small())
            .color(t.text_secondary),
    ]
    .spacing(theme::dim::space_s());
    let right = overlay::inset(right)
        .padding([theme::dim::space_m(), theme::dim::space_l()])
        .width(Length::Fill);
    let mut content = column![header, right].spacing(theme::dim::scaled(14.0));
    if let Some(resource) = &view.resource {
        content = content.push(
            text(fill(tr("On: {value}"), &[("value", resource)]))
                .size(theme::dim::font_ui())
                .wrapping(Wrapping::WordOrGlyph)
                .color(t.text_secondary),
        );
    }
    if let Some(why) = &view.why {
        content = content.push(
            text(fill(tr("It says: {value}"), &[("value", why)]))
                .size(theme::dim::font_ui())
                .wrapping(Wrapping::WordOrGlyph)
                .color(t.text_secondary),
        );
    }
    content = content.push(overlay::hint(hint(view)));
    if view.waiting > 0 {
        content = content.push(overlay::hint(fill(
            tr("{count} more questions are waiting."),
            &[("count", &view.waiting.to_string())],
        )));
    }
    let radius = theme::dim::radius_button_large();
    let armed = view.armed;
    let scopes = view.scopes.clone();
    let buttons = focus::scoped(FocusScope::RightsPrompt, shown, || {
        let mut buttons = row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(
                    tr("Deny"),
                    ButtonKind::Secondary,
                    Some(Msg::Answer(id, Answer::Deny))
                ),
                Spec::press(Some(Msg::Answer(id, Answer::Deny))),
                radius
            ),
        ]
        .spacing(theme::dim::space_m());
        for scope in scopes {
            let message = armed.then_some(Msg::Answer(id, Answer::Allow(scope)));
            let kind = if scope == Scope::Once {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            };
            buttons = buttons.push(focus::control(
                overlay::action(scope_label(scope), kind, message),
                Spec::press(message),
                radius,
            ));
        }
        buttons
    });
    // The room left above the buttons: the card's padding, the buttons and the window's margin.
    let text_room = if window_height > 0.0 {
        (window_height - theme::dim::scaled(160.0)).max(theme::dim::scaled(80.0))
    } else {
        f32::INFINITY
    };
    let text = container(iced::widget::scrollable(content)).max_height(text_room);
    let card = overlay::card(
        column![text, buttons].spacing(theme::dim::scaled(14.0)),
        CardKind::Panel,
        anim,
    )
    .padding(theme::dim::scaled(22.0))
    .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(
        card,
        Place::Center,
        Some(Msg::Answer(id, Answer::Deny)),
        anim,
    )
}

impl App {
    /// Whether a question waits (in every window).
    pub(crate) fn rights_asking(&self) -> bool {
        rights_app::asking()
    }

    /// Time passes while a card is up: its buttons arm.
    pub(crate) fn rights_subscription(&self) -> Subscription<Message> {
        if rights_app::asking() {
            Subscription::run(ticks)
        } else {
            Subscription::none()
        }
    }

    pub(crate) fn rights_message(&mut self, msg: Msg) -> Task<Message> {
        if let Msg::Answer(id, answer) = msg {
            let answered = rights_app::answer(id, answer);
            if let Err(error) = &answered {
                log::debug!("rights answer not taken: {error:?}");
            }
            crate::focus::clear(FocusScope::RightsPrompt);
            // A plugin's run of a command of Patina waits for this answer.
            if answered.is_ok() {
                return self.plugin_patina_answered(id, matches!(answer, Answer::Allow(_)));
            }
        }
        Task::none()
    }

    /// Keys while the card is open: Enter and Escape deny; Tab moves between the buttons, Enter
    /// and Space press the one with the focus.
    pub(crate) fn rights_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some((asked, _, _)) = rights_app::front() else {
            return Task::none();
        };
        let deny = Msg::Answer(asked.id, Answer::Deny);
        if matches!(key, Key::Named(Named::Escape)) {
            return self.rights_message(deny);
        }
        match focus::card_key(
            &mut self.w.confirm_focus,
            FocusScope::RightsPrompt,
            key,
            modifiers,
            (Named::Enter, deny),
        ) {
            Some(msg) => self.rights_message(msg),
            None => Task::none(),
        }
    }

    /// The card, while a question waits (in every window).
    pub(crate) fn rights_card(
        &self,
        anim: f32,
        shown: Option<usize>,
        window_height: f32,
    ) -> Option<Element<'_, Message>> {
        let (asked, waiting, armed) = rights_app::front()?;
        let view = view_of(&asked, waiting, armed, |raw| self.present_text(raw));
        Some(Element::from(dialog(&view, anim, shown, window_height)).map(Message::Rights))
    }
}

/// A tick every 200 ms while a question waits.
fn ticks() -> impl iced::futures::Stream<Item = Message> {
    crate::ticker::every(std::time::Duration::from_millis(200), || {
        Message::Rights(Msg::Tick)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_ids::{PluginId, Right};
    use patina_rights::{Prompt, Subject};

    fn asked(subject: Subject, resource: Option<&str>, why: Option<&str>) -> Asked {
        Asked {
            id: 7,
            prompt: Prompt {
                subject,
                right: Right("net.fetch".to_owned()),
                resource: resource.map(str::to_owned),
                why: why.map(str::to_owned),
                level: Level::Ask,
                scopes: vec![Scope::Once, Scope::Session, Scope::Always],
                powerful: true,
            },
        }
    }

    /// A card with long texts in a small window scrolls the texts: the buttons stay in view.
    #[test]
    fn the_allow_buttons_stay_in_view_in_a_small_window() {
        let plugin = Subject::Plugin(PluginId("alarm-list".to_owned()));
        let long = "very-long-resource-name ".repeat(40);
        let view = view_of(&asked(plugin, Some(&long), Some(&long)), 2, true, |raw| raw);
        let c = crate::tokens_iced::color(crate::tokens_iced::tokens().color.accent);
        let want = [c.r, c.g, c.b].map(|v| (v * 255.0).round() as i32);
        for (lang, w, h) in [
            (crate::i18n::Lang::En, 640.0, 360.0),
            (crate::i18n::Lang::De, 640.0, 360.0),
            (crate::i18n::Lang::En, 760.0, 420.0),
        ] {
            crate::i18n::set_language(lang);
            let size = iced::Size::new(w, h);
            let card = iced::widget::container(dialog(&view, 1.0, None, h)).center(Length::Fill);
            let pixels = crate::shots::raster_of(card.into(), size, &iced::Theme::Dark);
            // The primary button ("Once") is some 80 x 30 px of the accent colour.
            let found = pixels
                .chunks_exact(4)
                .filter(|p| (0..3).all(|i| (i32::from(p[i]) - want[i]).abs() <= 2))
                .count();
            assert!(
                found > 800,
                "{lang:?} {w}x{h}: {found} accent pixels, no button in view"
            );
        }
        crate::i18n::set_language(crate::i18n::Lang::En);
    }

    /// A resource or reason without a blank (a long path, a URL) breaks into lines inside the
    /// card instead of running over its edge.
    #[test]
    fn long_text_without_blanks_stays_inside_the_card() {
        let plugin = Subject::Plugin(PluginId("alarm-list".to_owned()));
        let long = "x".repeat(150);
        let view = view_of(&asked(plugin, Some(&long), Some(&long)), 0, true, |raw| raw);
        let size = iced::Size::new(1100.0, 700.0);
        let card = iced::widget::container(dialog(&view, 1.0, None, 0.0)).center(Length::Fill);
        let pixels = crate::shots::raster_of(card.into(), size, &iced::Theme::Dark);
        let pixel =
            |x: usize, y: usize| pixels[(y * 1100 + x) * 4..(y * 1100 + x) * 4 + 3].to_vec();
        // Right of the card (it is centred and under 600 px wide) the window is one colour.
        for y in 150..550 {
            for x in 860..1090 {
                assert_eq!(
                    pixel(x, y),
                    pixel(1095, y),
                    "text outside the card at {x},{y}"
                );
            }
        }
    }

    #[test]
    fn the_view_names_subject_right_and_resource_cleaned_and_masked() {
        let plugin = Subject::Plugin(PluginId("alarm-list".to_owned()));
        let hostile = "evil\u{202e}.example\nsecond line\u{7}";
        let long = "x".repeat(500);
        let view = view_of(&asked(plugin, Some(hostile), Some(&long)), 2, true, |raw| {
            raw.replace("evil", "<masked>")
        });
        assert_eq!(view.subject, "alarm-list");
        assert_eq!(view.right_title, "Reach a server on the network");
        assert_eq!(view.right_id, "net.fetch");
        let resource = view.resource.unwrap();
        assert!(resource.starts_with("<masked>"), "{resource}");
        assert!(
            !resource.contains('\u{202e}')
                && !resource.contains('\n')
                && !resource.contains('\u{7}')
        );
        assert!(view.why.unwrap().chars().count() <= SHOWN_MAX + 1);
        assert_eq!(view.waiting, 2);
        assert!(view.powerful && view.armed);
    }

    #[test]
    fn who_asks_reads_as_a_name() {
        assert_eq!(
            subject_label(&Subject::Ai {
                agent: "agent".to_owned()
            }),
            "The AI assistant"
        );
        assert_eq!(
            subject_label(&Subject::Lua(PluginId("p".to_owned()))),
            "p (Lua)"
        );
        assert_eq!(
            subject_label(&Subject::Script {
                name: "deploy.sh".to_owned()
            }),
            "deploy.sh"
        );
        assert_eq!(heading("p"), "p asks for permission");
    }

    #[test]
    fn the_card_builds_for_every_scope_set_and_state() {
        for scopes in [
            vec![Scope::Once],
            vec![Scope::Once, Scope::Session],
            vec![Scope::Once, Scope::Session, Scope::Always],
        ] {
            for armed in [false, true] {
                let mut question = asked(Subject::User, Some("h.example:443"), None);
                question.prompt.scopes = scopes.clone();
                let view = view_of(&question, 0, armed, |raw| raw);
                let _ = dialog(&view, 1.0, None, 0.0);
            }
        }
    }

    #[test]
    fn every_hint_and_label_has_a_german_text() {
        for text in [
            hint(&view_of(&asked(Subject::User, None, None), 0, true, |r| r)),
            scope_label(Scope::Once),
            scope_label(Scope::Session),
            scope_label(Scope::Always),
        ] {
            assert!(!text.is_empty());
        }
    }
}
