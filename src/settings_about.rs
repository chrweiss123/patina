// SPDX-License-Identifier: GPL-3.0-or-later
//! "About Patina" on the System page: the version, the licence and where the bundled parts
//! (fonts, icons) come from.

use iced::Element;

use crate::i18n::tr;
use crate::present_view::text;
use crate::settings_pages::{section, setting};
use crate::settings_ui::Message;
use crate::theme::dim;

/// The card: one row per fact, the value at the right.
pub fn card<'a>() -> Element<'a, Message> {
    let value =
        |text_: String| -> Element<'a, Message> { text(text_).size(dim::font_small()).into() };
    section(
        Some(tr("About Patina")),
        vec![
            setting(
                tr("Version").to_owned(),
                None,
                value(env!("CARGO_PKG_VERSION").to_owned()),
            ),
            setting(
                tr("Licence").to_owned(),
                Some(tr("The licences of the crates used are in THIRDPARTY.md.").to_owned()),
                value("GPL-3.0-or-later".to_owned()),
            ),
            setting(
                tr("Fonts").to_owned(),
                Some(
                    tr("Each under its own licence (SIL Open Font License, Bitstream Vera).")
                        .to_owned(),
                ),
                value("Inter, JetBrains Mono, DejaVu Sans Mono".to_owned()),
            ),
            setting(
                tr("Icons").to_owned(),
                Some(tr("Hugeicons Free, MIT License.").to_owned()),
                value("Hugeicons".to_owned()),
            ),
        ],
    )
}
