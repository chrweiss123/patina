// SPDX-License-Identifier: GPL-3.0-or-later
//! "Open link" and "Copy link" in the context menu of a pane: the link under the right click
//! (a program's link, OSC 8, first, else a URL in the text) is kept while the menu is open.
//! "Open link" does what a Ctrl+click does (`App::open_hyperlink`: the same check, the same
//! questions, `file://` only in a local pane); "Copy link" puts the real target into the
//! clipboard (masked in presentation mode, like every copy of terminal text).

use alacritty_terminal::grid::Dimensions;
use iced::{Point, Task};

use crate::session::PaneId;
use crate::view::CellMetrics;
use crate::{hostlinks, hyperlinks, App, Message, Pane};

/// The link under the right click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub pane: PaneId,
    /// The real target.
    pub uri: String,
    /// What the link's cells show and the visible word around it (see `hyperlinks::Span`).
    pub text: String,
    pub word: String,
    pub cut: bool,
    /// The pane shows this computer (`Pane::shows_local_folder`) when the menu opened.
    pub local: bool,
}

/// The usable link on the cell (`line`, `col`) of the grid: a program's link first, else a URL
/// in the text (host names do not count). `None` for a target that is never opened.
pub fn link_on_cell<T>(
    term: &alacritty_terminal::term::Term<T>,
    line: i32,
    col: usize,
) -> Option<(String, String, String, bool)> {
    if let Some(span) = hyperlinks::span_at(term, line, col) {
        return Some((span.link.url, span.text, span.word, span.cut));
    }
    let (link, host) = hostlinks::link_or_host_at(term, line, col, false)?;
    (host.is_none() && hyperlinks::accept(&link.url))
        .then(|| (link.url.clone(), link.url.clone(), link.url, false))
}

/// The link under `position` (window coordinates) in `pane`, drawn with cells of `metrics`.
pub fn at_click(pane: &Pane, position: Point, metrics: CellMetrics) -> Option<Target> {
    let origin = pane.origin.get()?;
    let column = ((position.x - origin.x) / metrics.width).floor();
    let row = ((position.y - origin.y) / metrics.height).floor();
    let term = pane.session.term.lock();
    if column < 0.0
        || row < 0.0
        || column as usize >= term.columns()
        || row as usize >= term.screen_lines()
    {
        return None;
    }
    let line = row as i32 - term.grid().display_offset() as i32;
    let (uri, text, word, cut) = link_on_cell(&*term, line, column as usize)?;
    drop(term);
    Some(Target {
        pane: pane.id,
        uri,
        text,
        word,
        cut,
        local: pane.shows_local_folder(),
    })
}

/// The host name under `position` (window coordinates) in `pane`, drawn with cells of
/// `metrics`, as `hostlinks` finds it (`host` or `user@host`; a URL is never one).
pub fn host_at_click(pane: &Pane, position: Point, metrics: CellMetrics) -> Option<String> {
    let origin = pane.origin.get()?;
    let column = ((position.x - origin.x) / metrics.width).floor();
    let row = ((position.y - origin.y) / metrics.height).floor();
    let term = pane.session.term.lock();
    if column < 0.0
        || row < 0.0
        || column as usize >= term.columns()
        || row as usize >= term.screen_lines()
    {
        return None;
    }
    let line = row as i32 - term.grid().display_offset() as i32;
    hostlinks::link_or_host_at(&*term, line, column as usize, true)?.1
}

impl App {
    /// The kept link of the menu, if it belongs to `pane`.
    fn take_menu_link(&mut self, pane: PaneId) -> Option<Target> {
        self.w.link_menu.take().filter(|target| target.pane == pane)
    }

    /// "Open link": as a Ctrl+click on it.
    pub(crate) fn menu_open_link(&mut self, pane: PaneId) -> Task<Message> {
        if let Some(target) = self.take_menu_link(pane) {
            self.open_hyperlink(
                &target.text,
                &target.word,
                &target.uri,
                target.cut,
                target.local,
            );
        }
        Task::none()
    }

    /// "Copy link": the real target into the clipboard.
    pub(crate) fn menu_copy_link(&mut self, pane: PaneId) -> Task<Message> {
        match self.take_menu_link(pane) {
            Some(target) => self.copy_to_clipboard(target.uri),
            None => Task::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::term_with;

    fn osc8(uri: &str, text: &str) -> String {
        format!("\x1b]8;;{uri}\x1b\\{text}\x1b]8;;\x1b\\")
    }

    #[test]
    fn finds_program_links_first_then_urls_in_the_text() {
        let term = term_with(
            3,
            60,
            &format!(
                "{} see https://example.org/a.\r\n",
                osc8("ssh://host", "box")
            ),
        );
        let (uri, text, _, cut) = link_on_cell(&term, 0, 1).expect("the program's link");
        assert_eq!(
            (uri.as_str(), text.as_str(), cut),
            ("ssh://host", "box", false)
        );
        let (uri, text, word, _) = link_on_cell(&term, 0, 12).expect("the URL");
        assert_eq!(uri, "https://example.org/a");
        assert_eq!((text.as_str(), word.as_str()), (uri.as_str(), uri.as_str()));
        assert!(link_on_cell(&term, 0, 5).is_none());
        assert!(link_on_cell(&term, 2, 0).is_none());
    }

    #[test]
    fn targets_that_never_open_are_not_offered() {
        let term = term_with(
            3,
            60,
            &format!(
                "{} mailto:a@example.org?bcc=b@example.org\r\n",
                osc8("javascript:alert(1)", "js")
            ),
        );
        assert!(link_on_cell(&term, 0, 0).is_none());
        assert!(link_on_cell(&term, 0, 10).is_none());
    }
}
