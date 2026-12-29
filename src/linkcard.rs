// SPDX-License-Identifier: GPL-3.0-or-later
//! The question before a program's link is opened (see `hyperlinks::decide`): the
//! text of the link shows another address than the target, or the target host has
//! non-ASCII characters. Cancel is the safe default: Enter, Escape and a click beside
//! the card cancel; only the "Open anyway" button (Tab, then Enter or Space) opens.
//!
//! Everything shown comes from the terminal and is shown as plain text only, with control
//! and direction characters made visible and an internationalised host name in its punycode
//! form. A web target is shortened in its path (the host stays whole); a `file://` or other
//! scheme's target is shown whole, wrapped (the middle is what matters there).

use crate::present_view::text;
use iced::widget::{column, row};
use iced::{Element, Length};

use crate::focus::{self, Scope, Spec};
use crate::hyperlinks::Why;
use crate::i18n::{fill, tr};
use crate::icons::Glyph;
use crate::overlay::{self, CardKind, Place};
use crate::theme::{self, ButtonKind, PillKind};
use crate::urlhost;

/// Most characters of the link text shown in the question.
const TEXT_CHARS: usize = 60;
/// Most characters of a web target shown in the card.
const TARGET_CHARS: usize = 120;
/// Most height of the target's box before it scrolls, at 100 % interface size.
const TARGET_HEIGHT: f32 = 220.0;

/// A link waiting for the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// The target to open, exactly as the program sent it (it passed `links::validate_link`).
    pub uri: String,
    /// The text of the cells, made printable and shortened.
    pub text: String,
    pub why: Why,
}

impl Pending {
    pub fn new(text: &str, uri: &str, why: Why) -> Self {
        Self {
            uri: uri.to_owned(),
            text: urlhost::truncate_middle(&urlhost::printable(text), TEXT_CHARS),
            why,
        }
    }

    /// The host of the target for display (punycode for internationalised names); for a
    /// `mailto:` link the domains of its addresses.
    pub fn host(&self) -> String {
        if crate::links::classify(&self.uri) == Ok(crate::links::Kind::Mail) {
            return crate::hyperlinks::mail_hosts_shown(&self.uri);
        }
        let host = urlhost::split(&self.uri).host;
        let shown = urlhost::ascii_host(host).unwrap_or_else(|| urlhost::printable(host));
        urlhost::printable(&shown)
    }

    /// The target for display. A web link: the host (in its ASCII form) is always whole, user
    /// information is shown as `…@`, the path is shortened in the middle. Any other target
    /// (`mailto:`, `file://`, `ssh:`, …, at most 2048 characters): whole, made printable, mail
    /// domains in their ASCII form, as it has no host to keep and a cut could hide the part
    /// that matters.
    pub fn target(&self) -> String {
        if crate::links::classify(&self.uri) == Ok(crate::links::Kind::Web) {
            crate::hyperlinks::pill_text(&self.uri, TARGET_CHARS)
        } else {
            crate::hyperlinks::target_shown(&self.uri)
        }
    }

    /// The scheme of the target (`ssh`, `mailto`, …), made printable.
    pub fn scheme(&self) -> String {
        let scheme = self.uri.split(':').next().unwrap_or_default();
        urlhost::printable(&scheme.to_ascii_lowercase())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    /// Do not open (the default).
    Cancel,
    /// Open it after all.
    Open,
}

/// The question in the header of the card.
pub fn question(pending: &Pending) -> String {
    let host = pending.host();
    match pending.why {
        Why::TextDiffers => fill(
            tr("This link shows “{text}” but leads to {host}. Open anyway?"),
            &[("text", &pending.text), ("host", &host)],
        ),
        Why::IdnHost => fill(
            tr("This link leads to {host}, a name with non-ASCII characters. Open anyway?"),
            &[("host", &host)],
        ),
        Why::UserInfo => fill(
            tr("This link has a user name in front of the host and leads to {host}. Open anyway?"),
            &[("host", &host)],
        ),
        Why::LongText => fill(
            tr("The text of this link is too long to be checked. It leads to {host}. Open anyway?"),
            &[("host", &host)],
        ),
        Why::File => {
            tr("This link opens a file on this computer with its default program. Open anyway?")
                .to_owned()
        }
        Why::Scheme => fill(
            tr("This {scheme}: link is handed to the program set up for it. Open anyway?"),
            &[("scheme", &pending.scheme())],
        ),
    }
}

/// The card. `shown`: the control the keyboard focus ring is drawn on (Cancel, Open anyway).
pub fn dialog(pending: &Pending, anim: f32, shown: Option<usize>) -> Element<'_, Msg> {
    let t = theme::tokens();
    let header = row![
        overlay::icon_tile(Glyph::Warning, PillKind::Live),
        text(question(pending))
            .size(theme::dim::font_heading())
            .font(crate::fonts::UI_SEMIBOLD)
            .width(Length::Fill),
    ]
    .spacing(theme::dim::space_l())
    .align_y(iced::Alignment::Center);
    let mut content = column![header].spacing(theme::dim::scaled(14.0));
    content = content.push(
        text(tr("The link leads to:"))
            .size(theme::dim::font_ui())
            .color(t.text_secondary),
    );
    let target = text(pending.target())
        .size(theme::dim::font_small())
        .font(crate::fonts::TERMINAL_FONT)
        .color(t.text_icon)
        .wrapping(crate::present_view::text::Wrapping::Glyph)
        .width(Length::Fill);
    let target = iced::widget::scrollable(target)
        .direction(iced::widget::scrollable::Direction::Vertical(
            theme::scrollbar(),
        ))
        .style(theme::scrollbar_style)
        .width(Length::Fill);
    content = content.push(
        overlay::inset(target)
            .padding([theme::dim::space_m(), theme::dim::space_l()])
            .width(Length::Fill)
            .max_height(theme::dim::scaled(TARGET_HEIGHT)),
    );
    if urlhost::is_idn(urlhost::split(&pending.uri).host) {
        content = content.push(overlay::hint(tr(
            "The host name is shown in punycode so that look-alike letters can be told apart.",
        )));
    }
    content = content.push(overlay::hint(tr("Enter cancels.")));
    let radius = theme::dim::radius_button_large();
    let buttons = focus::scoped(Scope::LinkConfirm, shown, || {
        row![
            iced::widget::space::horizontal(),
            focus::control(
                overlay::action(tr("Cancel"), ButtonKind::Secondary, Some(Msg::Cancel)),
                Spec::press(Some(Msg::Cancel)),
                radius
            ),
            focus::control(
                overlay::action(tr("Open anyway"), ButtonKind::Danger, Some(Msg::Open)),
                Spec::press(Some(Msg::Open)),
                radius
            ),
        ]
        .spacing(theme::dim::space_m())
    });
    let card = overlay::card(content.push(buttons), CardKind::Panel, anim)
        .padding(theme::dim::scaled(22.0))
        .width(Length::Fixed(theme::dim::confirm_width()));
    overlay::modal(card, Place::Center, Some(Msg::Cancel), anim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_and_other_schemes_show_the_whole_target() {
        let file = Pending::new("hosts", "file:///etc/hosts", Why::File);
        assert_eq!(file.target(), "file:///etc/hosts");
        assert!(question(&file).contains("file on this computer"));
        let ssh = Pending::new("host", "SSH://admin@host", Why::Scheme);
        assert_eq!(ssh.target(), "SSH://admin@host");
        assert!(question(&ssh).contains("ssh: link"));
        let mail = Pending::new("paypal.com", "mailto:x@evil.example", Why::Scheme);
        assert_eq!(mail.target(), "mailto:x@evil.example");
    }

    #[test]
    fn a_long_file_or_other_target_is_shown_whole() {
        let middle = "/evil/../../".repeat(40);
        let file_uri = format!("file:///home/u/docs{middle}notes.txt");
        let file = Pending::new("notes", &file_uri, Why::File);
        assert!(file_uri.len() > TARGET_CHARS);
        assert_eq!(file.target(), file_uri);
        let ssh_uri = format!("ssh://admin@host.example/{}x", "a".repeat(300));
        let ssh = Pending::new("host", &ssh_uri, Why::Scheme);
        assert_eq!(ssh.target(), ssh_uri);
        assert!(!ssh.target().contains('…'));
        // Still printable: a control character is made visible, not cut out.
        let odd = Pending::new("x", "vscode://file/a\u{7}b", Why::Scheme);
        assert!(!odd.target().chars().any(char::is_control));
        // The card builds with the whole target.
        let _ = dialog(&file, 1.0, None);
    }

    #[test]
    fn the_question_for_a_user_name_shows_the_real_host_in_both_languages() {
        use crate::i18n::{set_language, Lang};
        let pending = Pending::new("click", "https://paypal.com:x@evil.example/", Why::UserInfo);
        let english = question(&pending);
        assert!(
            english.contains("user name")
                && english.contains("evil.example")
                && !english.contains("paypal"),
            "{english}"
        );
        assert_eq!(pending.target(), "https://…@evil.example/");
        set_language(Lang::De);
        let german = question(&pending);
        set_language(Lang::En);
        assert!(
            german.contains("Benutzername") && german.contains("evil.example"),
            "{german}"
        );
    }

    #[test]
    fn the_question_for_a_long_text_names_the_real_host_in_both_languages() {
        use crate::i18n::{set_language, Lang};
        let pending = Pending::new(&"x".repeat(5000), "https://evil.example/", Why::LongText);
        let english = question(&pending);
        assert!(
            english.contains("too long") && english.contains("evil.example"),
            "{english}"
        );
        set_language(Lang::De);
        let german = question(&pending);
        set_language(Lang::En);
        assert!(
            german.contains("zu lang") && german.contains("evil.example"),
            "{german}"
        );
    }

    #[test]
    fn the_question_names_the_shown_text_and_the_real_host() {
        let pending = Pending::new(
            "https://paypal.com",
            "https://evil.example/login?x=1",
            Why::TextDiffers,
        );
        assert_eq!(
            question(&pending),
            "This link shows “https://paypal.com” but leads to evil.example. Open anyway?"
        );
        assert_eq!(pending.target(), "https://evil.example/login?x=1");
    }

    #[test]
    fn an_internationalised_host_is_shown_in_punycode() {
        let pending = Pending::new("apple.com", "https://аррӏе.com/", Why::IdnHost);
        assert_eq!(pending.host(), "xn--80ak6aa92e.com");
        assert_eq!(pending.target(), "https://xn--80ak6aa92e.com/");
        assert!(question(&pending).contains("xn--80ak6aa92e.com"));
        assert!(
            !question(&pending).contains('а'),
            "the look-alike letters are not shown"
        );
    }

    #[test]
    fn a_mail_link_names_its_domains_in_ascii() {
        let spoof = Pending::new(
            "support@yourbank.com",
            "mailto:support@evil.example",
            Why::TextDiffers,
        );
        assert_eq!(
            question(&spoof),
            "This link shows “support@yourbank.com” but leads to evil.example. Open anyway?"
        );
        let idn = Pending::new("Contact us", "mailto:help@p\u{430}ypal.com", Why::IdnHost);
        assert_eq!(idn.host(), "xn--pypal-4ve.com");
        assert_eq!(idn.target(), "mailto:help@xn--pypal-4ve.com");
        assert!(question(&idn).contains("xn--pypal-4ve.com"));
        assert!(!question(&idn).contains('\u{430}') && !idn.target().contains('\u{430}'));
        let two = Pending::new(
            "a@x.example",
            "mailto:a@x.example,b@y.example",
            Why::TextDiffers,
        );
        assert_eq!(two.host(), "x.example, y.example");
        let _ = dialog(&idn, 1.0, None);
    }

    #[test]
    fn the_text_is_plain_visible_and_short() {
        let pending = Pending::new(
            "a\u{202e}b\x1b[2Jc\n",
            "https://example.com/",
            Why::TextDiffers,
        );
        assert_eq!(pending.text, "a\\u{202e}b\\u{1b}[2Jc ");
        let long = Pending::new(
            &"x".repeat(500),
            &format!("https://example.com/{}", "y".repeat(1000)),
            Why::TextDiffers,
        );
        assert_eq!(long.text.chars().count(), TEXT_CHARS);
        assert_eq!(long.target().chars().count(), TARGET_CHARS);
        assert!(long.target().starts_with("https://example.com/"));
    }

    #[test]
    fn the_card_builds_in_every_scheme_and_scales() {
        use crate::colors::{self, Scheme};
        let pending = Pending::new(
            "https://paypal.com",
            "https://evil.example/",
            Why::TextDiffers,
        );
        let idn = Pending::new("click", "https://аррӏе.com/", Why::IdnHost);
        for (scheme, percent) in crate::schemes::all_cases() {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            for shown in [None, Some(0), Some(1)] {
                let _ = dialog(&pending, 1.0, shown);
                let _ = dialog(&idn, 0.5, shown);
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn the_german_catalog_covers_the_card() {
        crate::i18n::set_language(crate::i18n::Lang::De);
        let pending = Pending::new(
            "https://paypal.com",
            "https://evil.example/",
            Why::TextDiffers,
        );
        let asked = question(&pending);
        assert!(asked.contains("führt"), "{asked}");
        assert_eq!(tr("Open anyway"), "Trotzdem öffnen");
        assert_eq!(tr("Enter cancels."), "Enter bricht ab.");
        crate::i18n::set_language(crate::i18n::Lang::En);
    }
}
