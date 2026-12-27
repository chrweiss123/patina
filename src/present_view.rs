// SPDX-License-Identifier: GPL-3.0-or-later
//! Presentation mode in every view: the text widgets Patina builds mask what the mode hides.
//!
//! Every module of the interface takes [`text`], [`text_input`] and [`span`] from here
//! instead of from `iced::widget` (a test checks the sources). While presentation mode is
//! on, [`App::render`](crate::App) puts the masking here first, so every card, panel, list,
//! menu, notice and header shows host names, users, addresses, tokens, e-mail addresses and
//! the user's own patterns masked, without each of them having to know about the mode. A
//! text that cannot be searched in time is masked whole, like the terminal (fail closed).
//!
//! An input field cannot show a masked value (each edit would write the dots back), so a
//! field whose value holds something to mask shows its value as dots (the toolkit's secure
//! mode): typing, deleting and pasting still work, copying out of it does not. A multi-line
//! editor has no such mode: its highlighter ([`Hide`]) draws what is masked invisible, the
//! cursor and the editing stay as they are.
//!
//! The masking stays set after the view is built: parts that are laid out later (the
//! `responsive` cards) build their text then.

use std::borrow::Cow;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use iced::advanced::text::highlighter::{Format, Highlighter};

use crate::present::Masker;

/// The text widget's module (its types and styles), for `text::Wrapping` and the like.
pub mod text {
    pub use iced::widget::text::*;
}

/// The input field's module (its ids and styles).
pub mod text_input {
    pub use iced::widget::text_input::*;
}

thread_local! {
    /// The masking of the views while presentation mode is on.
    static MASKER: RefCell<Option<Rc<Masker>>> = const { RefCell::new(None) };
    /// Tests: every text the widgets here were given (after the masking).
    #[cfg(test)]
    static SHOWN: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// The masking the views use from now on (`None`: presentation mode is off).
pub fn set(masker: Option<Rc<Masker>>) {
    MASKER.with(|cell| *cell.borrow_mut() = masker);
}

/// `content` as the views show it: masked while presentation mode is on.
pub fn shown<'a>(content: impl Into<Cow<'a, str>>) -> Cow<'a, str> {
    let content = content.into();
    MASKER.with(|cell| match cell.borrow().as_deref() {
        Some(masker) => {
            let masked = masker.text(&content);
            if masked == *content {
                content
            } else {
                Cow::Owned(masked)
            }
        }
        None => content,
    })
}

/// `parts` as the views show them, masked as one text (so a find that runs over two of them
/// is seen) and cut again where they meet. The masking keeps the number of characters.
pub fn shown_parts<'s>(parts: impl IntoIterator<Item = &'s str>) -> Vec<String> {
    let parts: Vec<&str> = parts.into_iter().collect();
    let whole = parts.concat();
    let mut masked = shown(whole.as_str())
        .chars()
        .collect::<Vec<char>>()
        .into_iter();
    parts
        .iter()
        .map(|part| masked.by_ref().take(part.chars().count()).collect())
        .collect()
}

/// Which masking the views use (`None`: presentation mode is off): a text editor's
/// highlighter runs again when it changes.
pub fn generation() -> Option<u64> {
    MASKER.with(|cell| cell.borrow().as_deref().map(Masker::id))
}

/// What the views mask in one `line` (byte ranges, sorted; blanks inside stay as they are).
pub fn hidden(line: &str) -> Vec<Range<usize>> {
    MASKER.with(|cell| {
        cell.borrow()
            .as_deref()
            .map_or_else(Vec::new, |masker| masker.finds(line).to_vec())
    })
}

/// The highlighter of a multi-line editor while presentation mode is on: what the mode
/// masks is drawn invisible ([`hide_format`]). Its settings are [`generation`].
pub struct Hide {
    generation: Option<u64>,
    line: usize,
}

impl Highlighter for Hide {
    type Settings = Option<u64>;
    type Highlight = ();
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, ())>;

    fn new(settings: &Self::Settings) -> Self {
        Hide {
            generation: *settings,
            line: 0,
        }
    }

    fn update(&mut self, settings: &Self::Settings) {
        self.generation = *settings;
        self.line = 0;
    }

    fn change_line(&mut self, line: usize) {
        self.line = self.line.min(line);
    }

    fn highlight_line(&mut self, line: &str) -> Self::Iterator<'_> {
        self.line += 1;
        let hidden = if self.generation.is_some() {
            hidden(line)
        } else {
            Vec::new()
        };
        hidden
            .into_iter()
            .map(|range| (range, ()))
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn current_line(&self) -> usize {
        self.line
    }
}

/// How [`Hide`] draws what it found: invisible.
pub fn hide_format(_: &(), _: &iced::Theme) -> Format<iced::Font> {
    Format {
        color: Some(iced::Color::TRANSPARENT),
        font: None,
    }
}

/// Whether the views mask something in `content`.
fn masks(content: &str) -> bool {
    MASKER.with(|cell| {
        cell.borrow()
            .as_deref()
            .is_some_and(|masker| masker.text(content) != content)
    })
}

#[cfg(test)]
fn record(content: &str) {
    SHOWN.with(|cell| {
        if let Some(shown) = cell.borrow_mut().as_mut() {
            shown.push(content.to_owned());
        }
    });
}

#[cfg(not(test))]
fn record(_content: &str) {}

/// Tests: from now on every text the widgets here are given is kept, until [`take_shown`].
#[cfg(test)]
pub fn start_recording() {
    SHOWN.with(|cell| *cell.borrow_mut() = Some(Vec::new()));
}

/// Tests: the texts kept since [`start_recording`] (the recording stops).
#[cfg(test)]
pub fn take_shown() -> Vec<String> {
    SHOWN.with(|cell| cell.borrow_mut().take().unwrap_or_default())
}

/// `iced::widget::text`, masked while presentation mode is on.
pub fn text<'a, Theme, Renderer>(
    content: impl text::IntoFragment<'a>,
) -> iced::widget::Text<'a, Theme, Renderer>
where
    Theme: text::Catalog + 'a,
    Renderer: iced::advanced::text::Renderer,
{
    let content = shown(content.into_fragment());
    record(&content);
    iced::widget::text(content)
}

/// `iced::widget::span`, masked while presentation mode is on. A find that runs over two
/// spans is only seen when the whole line was passed through [`shown`] before it was split.
pub fn span<'a, Link, Font>(
    content: impl text::IntoFragment<'a>,
) -> iced::widget::text::Span<'a, Link, Font> {
    let content = shown(content.into_fragment());
    record(&content);
    iced::widget::span(content)
}

/// `iced::widget::text_input`: while presentation mode is on, a value that holds something
/// to mask is shown as dots (see the module docs).
pub fn text_input<'a, Message, Theme, Renderer>(
    placeholder: &str,
    value: &str,
) -> iced::widget::TextInput<'a, Message, Theme, Renderer>
where
    Message: Clone,
    Theme: text_input::Catalog + 'a,
    Renderer: iced::advanced::text::Renderer,
{
    let secure = masks(value);
    record(if secure { "" } else { value });
    iced::widget::text_input(placeholder, value).secure(secure)
}

#[cfg(test)]
#[path = "present_cover.rs"]
mod cover;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::redact::Category;
    use crate::present::MASK;

    /// The items of a `use` list (`a, b::{c, d}, e`) at its top level.
    fn use_items(list: &str) -> Vec<String> {
        let (mut items, mut depth, mut item) = (Vec::new(), 0, String::new());
        for c in list.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    items.push(std::mem::take(&mut item).trim().to_owned());
                    continue;
                }
                _ => {}
            }
            item.push(c);
        }
        items.push(item.trim().to_owned());
        items
    }

    /// The direct uses of iced's text widgets in `code` (they would show unmasked text).
    fn direct_uses(code: &str) -> Vec<String> {
        const NAMES: [&str; 3] = ["text", "text_input", "span"];
        let mut found = Vec::new();
        for (at, _) in code.match_indices("use iced::widget::") {
            let rest = &code[at + "use iced::widget::".len()..];
            let list = &rest[..rest.find(';').unwrap_or(rest.len())];
            let list = list
                .strip_prefix('{')
                .and_then(|l| l.strip_suffix('}'))
                .unwrap_or(list);
            found.extend(
                use_items(list)
                    .into_iter()
                    .filter(|item| NAMES.contains(&item.as_str())),
            );
        }
        for name in NAMES {
            let call = format!("widget::{name}(");
            for (at, _) in code.match_indices(&call) {
                let before = &code[..at];
                if !before.ends_with("present_view::") {
                    found.push(call.clone());
                }
            }
        }
        found
    }

    #[test]
    fn every_view_takes_its_text_widgets_from_here() {
        // A text built with iced's own widgets would show what presentation mode hides.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut folders = vec![root];
        let mut files = 0;
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).expect("the sources") {
                let path = entry.expect("an entry").path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs")
                    || path
                        .file_name()
                        .is_some_and(|name| name == "present_view.rs")
                {
                    continue;
                }
                files += 1;
                let source = std::fs::read_to_string(&path).expect("a source");
                let code = source
                    .split("#[cfg(test)]\nmod tests")
                    .next()
                    .unwrap_or(&source);
                let found = direct_uses(code);
                assert!(
                    found.is_empty(),
                    "{}: {found:?} (take them from crate::present_view)",
                    path.display()
                );
            }
        }
        assert!(files > 100);
        assert_eq!(
            direct_uses("use iced::widget::{button, text, text::Wrapping};\nwidget::span(x)"),
            ["text", "widget::span("]
        );
        assert!(
            direct_uses("crate::present_view::text(x); use iced::widget::text_editor;").is_empty()
        );
    }

    #[test]
    fn texts_are_masked_only_while_a_masking_is_set() {
        set(None);
        assert_eq!(shown("ping 10.1.2.3"), "ping 10.1.2.3");
        let masker = Masker::new(&Category::ALL, &[], vec!["db-7".to_owned()], vec![]);
        set(Some(Rc::new(masker)));
        assert_eq!(
            shown("ping 10.1.2.3 on db-7"),
            format!(
                "ping {} on {}",
                MASK.to_string().repeat(8),
                MASK.to_string().repeat(4)
            )
        );
        assert!(matches!(shown("nothing here"), Cow::Borrowed(_)));
        assert!(masks("db-7"));
        assert!(!masks("db"));
        set(None);
        assert!(!masks("db-7"));
    }

    #[test]
    fn an_editor_hides_what_is_masked() {
        let masker = Masker::new(&Category::ALL, &[], vec![], vec![]);
        set(Some(Rc::new(masker)));
        let mut hide = Hide::new(&generation());
        let line = "ping 10.1.2.3 now";
        let found: Vec<_> = hide.highlight_line(line).map(|(range, ())| range).collect();
        assert_eq!(found, [5..13]);
        assert_eq!(hide.current_line(), 1);
        set(None);
        let mut hide = Hide::new(&generation());
        assert_eq!(hide.highlight_line(line).count(), 0);
    }

    #[test]
    fn parts_are_masked_as_one_text() {
        let masker = Masker::new(&Category::ALL, &[], vec![], vec![]);
        set(Some(Rc::new(masker)));
        let parts = shown_parts(["ssh 10.1", ".2.3", " now"]);
        set(None);
        let dots = |n: usize| MASK.to_string().repeat(n);
        assert_eq!(
            parts,
            [format!("ssh {}", dots(4)), dots(4), " now".to_owned()]
        );
        assert_eq!(shown_parts(["a", "b"]), ["a", "b"]);
    }

    #[test]
    fn the_widgets_record_what_they_show() {
        let masker = Masker::new(&Category::ALL, &[], vec![], vec![]);
        set(Some(Rc::new(masker)));
        start_recording();
        let _: iced::widget::Text<'_> = text("mail bob@example.org");
        let _: iced::widget::text::Span<'_, (), iced::Font> = span("x 10.0.0.1");
        let _: iced::widget::TextInput<'_, ()> = text_input("", "10.0.0.1");
        let shown = take_shown();
        set(None);
        assert_eq!(shown.len(), 3);
        assert!(shown
            .iter()
            .all(|s| !s.contains("example.org") && !s.contains("10.0")));
    }
}
