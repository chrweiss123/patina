//! The presentation mode's part of the settings: its rows on Settings → Security & privacy →
//! Privacy and the change of its mask. Kept apart from `present_app.rs` (which needs the whole
//! `App`) so the settings pages build without it.

use crate::present_view::text;
use iced::widget::{column, row};
use iced::Element;

use crate::config::Settings;
use crate::i18n::{fill, tr};
use crate::modules::case::evidence::redact::Category;
use crate::settings_pages::{muted, row_label, switch};
use crate::settings_ui::{Change, Message as SettingsMessage};
use crate::theme::dim;

/// `mask` with `category` ticked or not, in the order of `Category::ALL`.
pub(crate) fn ticked(mask: Vec<Category>, category: Category, on: bool) -> Vec<Category> {
    Category::ALL
        .into_iter()
        .filter(|known| {
            if *known == category {
                on
            } else {
                mask.contains(known)
            }
        })
        .collect()
}

/// The rows of Settings → Terminal → Presentation mode: what is masked (the own patterns are
/// the evidence log's, edited there).
pub(crate) fn settings_rows<'a>(
    settings: &'a Settings,
    keymap: &'a crate::keymap::Keymap,
) -> Vec<Element<'a, SettingsMessage>> {
    let shortcut = keymap.shortcut_label(crate::keymap::Action::TogglePresentation);
    let about = if shortcut.is_empty() {
        tr("Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar.").to_owned()
    } else {
        fill(
            tr("Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar or {key}."),
            &[("key", &shortcut)],
        )
    };
    let mut list = column![row_label(tr("Mask")), muted(about)].spacing(dim::space_s());
    for category in Category::ALL {
        let on = settings.presentation.mask.contains(&category);
        list = list.push(
            row![
                switch(on, move |on| Change::PresentationMask(category, on)),
                text(tr(category.label())).size(dim::font_ui()),
            ]
            .spacing(dim::space_m())
            .align_y(iced::Alignment::Center),
        );
    }
    list = list.push(muted(
        tr("Own patterns are those of the evidence log (above). Programs in the panes still see the real text.").to_owned(),
    ));
    vec![iced::widget::container(list)
        .padding([dim::space_l(), 0.0])
        .into()]
}
