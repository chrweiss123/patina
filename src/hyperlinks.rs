// SPDX-License-Identifier: GPL-3.0-or-later
//! Links that programs attach to their output (OSC 8: `ESC ] 8 ; params ; URI ST`
//! text `ESC ] 8 ; ; ST`).
//!
//! The terminal stores the link on the cells. Patina only ever looks at it to
//!
//! * underline text whose link is usable (http/https that passes
//!   [`links::validate_link`], the same check plain URLs go through),
//! * show the real target while the pointer is over it, and
//! * open it on Ctrl+click, after the decision of [`decide`].
//!
//! Everything else (`file:`, `javascript:`, `ssh:`, custom schemes, relative or
//! empty targets, targets over [`MAX_URI_BYTES`]) is ignored: not underlined, not
//! clickable, treated as plain text. Programs cannot make Patina do anything
//! else: the `id=` parameter only groups the cells of one link.
//!
//! # When Patina asks before opening
//!
//! Only two rules, both on the *target* and the *visible text* of the cells:
//!
//! 1. The text itself looks like a web address (it, or a word of it, starts with
//!    `http://`, `https://` or `www.`, or all of it looks like a domain name such as
//!    `example.com/path`) and its host differs from the host of the target. Hosts are
//!    compared in their ASCII (punycode) form, in lower case, without a leading `www.`,
//!    a trailing dot, port and user information (so `https://good.com@evil.com` is
//!    `evil.com`). Nothing else is compared: not the path, not the scheme.
//! 2. The host of the target is an internationalised name (a non-ASCII character
//!    or an `xn--` label), whatever the text says: look-alike characters are the
//!    classic trick, and a link that is honest about it can be confirmed once.
//!
//! IP literals, ports and other targets open directly unless rule 1 applies. Plain
//! URLs found in the text (not sent by a program) are not asked about: what you see
//! is what opens.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::Term;

use crate::links::{self, Link};
use crate::search::{joined_cells, piece_containing, LineCell, Pos};
use crate::urlhost;

/// Longest target that is considered (bytes); a longer one is ignored.
pub const MAX_URI_BYTES: usize = 2048;
/// Most characters of the visible text that are kept for comparing and showing.
const MAX_TEXT_CHARS: usize = 512;

/// Is the target of a hyperlink usable (see the module documentation)?
pub fn accept(uri: &str) -> bool {
    uri.len() <= MAX_URI_BYTES && links::validate_link(uri).is_ok()
}

/// What to do when the user Ctrl+clicks a hyperlink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Open it right away.
    Open,
    /// Ask first.
    Ask(Why),
    /// Do nothing: the target is not usable.
    Ignore,
}

/// Why Patina asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The text shows another address than the target leads to.
    TextDiffers,
    /// The target host contains non-ASCII characters (or is punycode).
    IdnHost,
}

/// Words of `text` that start like a web address, with the characters around
/// them (quotes, brackets, trailing punctuation) cut off.
fn address_words(text: &str) -> impl Iterator<Item = &str> {
    text.split_whitespace().map(|word| word.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '\'' | '`' | ',' | ';' | ':' | '!' | '?' | '*' | '\u{201c}'..='\u{201f}' | '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201b}'))).filter(|word| {
        let lower = word.to_ascii_lowercase();
        lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.")
    })
}

/// Does the whole text look like a domain name with an optional path
/// (`[a-z0-9.-]+\.[a-z]{2,}(/…)?`, letters of any script, optional port)?
fn looks_like_domain(text: &str) -> bool {
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return false;
    }
    let parts = urlhost::split(text);
    if !parts.userinfo.is_empty() || parts.host.is_empty() {
        return false;
    }
    let host = parts.host.trim_end_matches('.');
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || labels.iter().any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-')) {
        return false;
    }
    if !labels.iter().all(|label| label.chars().all(|c| c.is_alphanumeric() || c == '-')) {
        return false;
    }
    let last = labels[labels.len() - 1];
    last.chars().count() >= 2 && (last.chars().all(char::is_alphabetic) || last.to_ascii_lowercase().starts_with("xn--"))
}

/// The hosts that the visible text claims to be: one per word that starts like a
/// web address, or the single one if the whole text looks like a domain.
pub fn claimed_hosts(text: &str) -> Vec<String> {
    let text = text.trim();
    let mut hosts: Vec<String> = address_words(text).filter_map(|word| comparable(urlhost::split(word).host)).collect();
    if hosts.is_empty() && looks_like_domain(text) {
        hosts.extend(comparable(urlhost::split(text).host));
    }
    hosts
}

fn comparable(host: &str) -> Option<String> {
    urlhost::comparable_host(host)
}

/// The decision for a link whose cells show `text` and whose target is `uri`.
pub fn decide(text: &str, uri: &str) -> Verdict {
    if !accept(uri) {
        return Verdict::Ignore;
    }
    let host = urlhost::split(uri).host;
    let Some(target) = comparable(host) else {
        return Verdict::Ignore;
    };
    if claimed_hosts(text).iter().any(|claimed| *claimed != target) {
        return Verdict::Ask(Why::TextDiffers);
    }
    if urlhost::is_idn(host) {
        return Verdict::Ask(Why::IdnHost);
    }
    Verdict::Open
}

/// The hyperlink on a cell if it is usable.
fn usable(cell: &Cell) -> Option<Hyperlink> {
    cell.hyperlink().filter(|link| accept(link.uri()))
}

/// A hyperlink in the grid: where it is, where it leads and what it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// First and last cell (in a soft-wrapped line over several rows) and the target.
    pub link: Link,
    /// The visible text (trimmed, at most [`MAX_TEXT_CHARS`] characters).
    pub text: String,
}

/// The cell range of a [`LineCell`]'s hyperlink in `row`.
fn cell_link(grid: &alacritty_terminal::grid::Grid<Cell>, cell: &LineCell) -> Option<Hyperlink> {
    usable(&grid[Line(cell.line)][Column(cell.col)])
}

/// The usable hyperlink under the cell (`line`, `col`), found over the whole logical
/// line, so a link that wraps over several rows is one span. Cells belong to the same
/// link only if target and id are the same and they touch.
pub fn span_at<T>(term: &Term<T>, line: i32, col: usize) -> Option<Span> {
    let grid = term.grid();
    if line < grid.topmost_line().0 || line > grid.bottommost_line().0 || col >= grid.columns() {
        return None;
    }
    // Cheap exit for the (usual) cell without a link: nothing is allocated.
    let here = &grid[Line(line)][Column(col)];
    if here.hyperlink().is_none() && !here.flags.intersects(Flags::WIDE_CHAR_SPACER) {
        return None;
    }
    let (first, last) = piece_containing(grid, line);
    let cells = joined_cells(grid, first, last);
    let at = Pos::new(line, col);
    let index = cells.iter().position(|cell| cell.first() <= at && at <= cell.last())?;
    let link = cell_link(grid, &cells[index])?;
    let same = |cell: &LineCell| cell_link(grid, cell).is_some_and(|other| other == link);
    let mut start = index;
    while start > 0 && same(&cells[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < cells.len() && same(&cells[end + 1]) {
        end += 1;
    }
    let text: String = cells[start..=end].iter().map(|cell| cell.c).take(MAX_TEXT_CHARS).collect();
    Some(Span {
        link: Link { start: cells[start].first(), end: cells[end].last(), url: link.uri().to_owned() },
        text: text.trim().to_owned(),
    })
}

/// Is there a usable hyperlink on this cell? (Cheap: no allocation, no scanning.)
pub fn has_link<T>(term: &Term<T>, line: i32, col: usize) -> bool {
    let grid = term.grid();
    line >= grid.topmost_line().0 && line <= grid.bottommost_line().0 && col < grid.columns() && usable(&grid[Line(line)][Column(col)]).is_some()
}

// ---------------------------------------------------------------------------
// What the hover shows
// ---------------------------------------------------------------------------

/// The text of the hover pill: the real target, shortened in the middle, with an
/// internationalised host in its punycode form.
pub fn pill_text(uri: &str, max_chars: usize) -> String {
    let (shown, _) = urlhost::display_url(uri);
    urlhost::truncate_middle(&shown, max_chars)
}

/// Which side of the pane the pill sits on: bottom left, unless the pointer is in
/// that corner (the pill would hide what it points at), then bottom right.
pub fn pill_on_left(pointer_x: f32, pointer_y: f32, pane_width: f32, pane_height: f32, pill_width: f32, pill_height: f32) -> bool {
    let margin = 8.0;
    let in_row = pointer_y >= pane_height - pill_height - 2.0 * margin;
    !(in_row && pointer_x <= pill_width + 2.0 * margin && pill_width + 2.0 * margin <= pane_width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::term_with;

    // ---- target validation: the same table as plain links ----

    #[test]
    fn targets_pass_the_same_check_as_plain_links() {
        let table = [
            ("http://example.org", true),
            ("https://example.org/a?b=c", true),
            ("HTTPS://example.org", true),
            ("https://[::1]:8080/", true),
            ("", false),
            ("javascript:alert(1)", false),
            ("JavaScript://example.org/%0aalert(1)", false),
            ("file:///etc/passwd", false),
            ("ftp://example.org", false),
            ("data:text/html,x", false),
            ("ssh://host", false),
            ("vscode://file/x", false),
            ("example.org", false),
            ("/relative/path", false),
            ("http://", false),
            ("https:// example.org", false),
            ("-oExample", false),
            ("https://example.org/\u{7}", false),
            ("https://example.org/\n", false),
            ("https://example.org/\x1b[31m", false),
            ("https://example.org/\u{9b}", false),
            ("https://example.org/\u{202e}evil", false),
            ("https://example.org/a\tb", false),
            ("https://:80/", false),
            ("https://@/", false),
        ];
        for (uri, expected) in table {
            assert_eq!(accept(uri), expected, "{uri:?}");
            assert_eq!(links::is_openable(uri), expected, "{uri:?}");
        }
    }

    #[test]
    fn targets_over_the_byte_limit_are_ignored() {
        let long = format!("https://example.org/{}", "a".repeat(MAX_URI_BYTES));
        assert!(!accept(&long));
        let fits = format!("https://example.org/{}", "a".repeat(MAX_URI_BYTES - "https://example.org/".len()));
        assert_eq!(fits.len(), MAX_URI_BYTES);
        assert!(accept(&fits));
        // Multi-byte characters count in bytes.
        let wide = format!("https://example.org/{}", "ü".repeat(MAX_URI_BYTES / 2));
        assert!(!accept(&wide));
    }

    // ---- the decision ----

    #[test]
    fn deciding_whether_to_ask() {
        use Verdict::*;
        use Why::*;
        let table: &[(&str, &str, Verdict)] = &[
            // The text says nothing about an address.
            ("click here", "https://example.com/a", Open),
            ("Documentation", "https://docs.example.com/", Open),
            ("", "https://example.com/", Open),
            ("v1.2.3", "https://example.com/", Open),
            ("e.g.", "https://example.com/", Open),
            // The text shows the same host.
            ("https://example.com", "https://example.com/path", Open),
            ("example.com", "https://example.com/path", Open),
            ("www.example.com", "https://example.com/", Open),
            ("example.com", "https://www.example.com/", Open),
            ("HTTPS://EXAMPLE.COM/x", "https://example.com/y", Open),
            ("https://example.com.", "https://example.com/", Open),
            ("example.com:8080", "https://example.com:9090/", Open),
            ("https://example.com:443/a", "https://example.com/b", Open),
            ("  https://example.com  ", "https://example.com/", Open),
            ("\"https://example.com\"", "https://example.com/", Open),
            ("(https://example.com)", "https://example.com/", Open),
            // The text shows another host.
            ("https://paypal.com", "https://evil.example/", Ask(TextDiffers)),
            ("paypal.com", "https://evil.example/", Ask(TextDiffers)),
            ("www.paypal.com/login", "https://evil.example/", Ask(TextDiffers)),
            ("Visit https://paypal.com now", "https://evil.example/", Ask(TextDiffers)),
            ("https://example.com", "https://example.com.evil.example/", Ask(TextDiffers)),
            ("https://example.com", "https://sub.example.com/", Ask(TextDiffers)),
            ("example.com", "https://notexample.com/", Ask(TextDiffers)),
            ("https://example.com/", "http://example.org/", Ask(TextDiffers)),
            ("README.md", "https://github.com/x/README.md", Ask(TextDiffers)),
            ("https://a.com and https://b.com", "https://a.com/", Ask(TextDiffers)),
            // User information tricks: the real host is after the @.
            ("https://good.com@evil.com", "https://good.com@evil.com/", Open),
            ("https://good.com", "https://good.com@evil.com/", Ask(TextDiffers)),
            ("https://good.com", "https://evil.com@good.com/", Open),
            ("https://good.com", "https://good.com\\@evil.com/", Open),
            // IP literals: only the text matters.
            ("click", "http://192.168.0.1/", Open),
            // A bare IP address is not read as a domain name in the text; the same address is honest anyway.
            ("192.168.0.1", "http://192.168.0.1/x", Open),
            ("http://192.168.0.2/", "http://192.168.0.1/x", Ask(TextDiffers)),
            ("https://paypal.com", "http://[::1]/", Ask(TextDiffers)),
            // Internationalised hosts always ask.
            ("click", "https://аррӏе.com/", Ask(IdnHost)),
            ("click", "https://xn--80ak6aa92e.com/", Ask(IdnHost)),
            ("bücher.de", "https://xn--bcher-kva.de/", Ask(IdnHost)),
            ("apple.com", "https://аррӏе.com/", Ask(TextDiffers)),
            ("https://аррӏе.com", "https://аррӏе.com/", Ask(IdnHost)),
            // Not usable at all.
            ("https://example.com", "file:///etc/passwd", Ignore),
            ("click", "javascript:alert(1)", Ignore),
            ("click", "ssh://example.com", Ignore),
            ("click", "", Ignore),
            ("click", "https://example.com/\n", Ignore),
        ];
        for &(text, uri, expected) in table {
            assert_eq!(decide(text, uri), expected, "text {text:?}, target {uri:?}");
        }
    }

    #[test]
    fn uppercase_trailing_dot_and_ports_do_not_matter() {
        assert_eq!(decide("EXAMPLE.COM", "https://example.com:8443/"), Verdict::Open);
        assert_eq!(decide("example.com.", "https://EXAMPLE.com./"), Verdict::Open);
        assert_eq!(decide("https://example.com:1/", "https://example.com:2/"), Verdict::Open);
    }

    #[test]
    fn domain_looks_are_conservative() {
        assert!(looks_like_domain("example.com"));
        assert!(looks_like_domain("sub.example.co.uk/path?x=1"));
        assert!(looks_like_domain("bücher.de"));
        assert!(looks_like_domain("example.com:8080/x"));
        assert!(!looks_like_domain("example"));
        assert!(!looks_like_domain("e.g."));
        assert!(!looks_like_domain("a.b"));
        assert!(!looks_like_domain("hello world.com"));
        assert!(!looks_like_domain("-a.example.com"));
        assert!(!looks_like_domain("a..com"));
        assert!(!looks_like_domain("user@example.com"));
        assert!(!looks_like_domain("1.2.3"));
        assert!(!looks_like_domain(""));
    }

    // ---- the hover text ----

    #[test]
    fn the_pill_shows_the_real_target_made_safe() {
        assert_eq!(pill_text("https://example.com/a", 80), "https://example.com/a");
        assert_eq!(pill_text("https://аррӏе.com/login", 80), "https://xn--80ak6aa92e.com/login");
        let long = format!("https://example.com/{}", "x".repeat(300));
        let shown = pill_text(&long, 50);
        assert_eq!(shown.chars().count(), 50);
        assert!(shown.starts_with("https://example.com/") && shown.contains('…'));
    }

    #[test]
    fn the_pill_moves_out_of_the_way_of_the_pointer() {
        // 400 x 300 pane, pill 120 x 20.
        assert!(pill_on_left(200.0, 100.0, 400.0, 300.0, 120.0, 20.0));
        assert!(!pill_on_left(50.0, 290.0, 400.0, 300.0, 120.0, 20.0));
        assert!(pill_on_left(300.0, 290.0, 400.0, 300.0, 120.0, 20.0));
        // A pill as wide as the pane stays where it is.
        assert!(pill_on_left(50.0, 290.0, 130.0, 300.0, 120.0, 20.0));
    }

    // ---- spans in the grid ----

    fn osc8(uri: &str, id: Option<&str>, text: &str) -> String {
        let params = id.map(|id| format!("id={id}")).unwrap_or_default();
        format!("\x1b]8;{params};{uri}\x1b\\{text}\x1b]8;;\x1b\\")
    }

    #[test]
    fn a_program_link_is_found_on_all_its_cells() {
        let term = term_with(3, 40, &format!("see {} ok\r\n", osc8("https://example.com/a", None, "the docs")));
        let span = span_at(&term, 0, 4).expect("link at its first cell");
        assert_eq!(span.link.url, "https://example.com/a");
        assert_eq!(span.text, "the docs");
        assert_eq!((span.link.start, span.link.end), (Pos::new(0, 4), Pos::new(0, 11)));
        assert_eq!(span_at(&term, 0, 11).as_ref(), Some(&span));
        assert!(span_at(&term, 0, 3).is_none());
        assert!(span_at(&term, 0, 12).is_none());
        assert!(span_at(&term, 1, 4).is_none());
        assert!(span_at(&term, 99, 4).is_none());
        assert!(has_link(&term, 0, 4) && !has_link(&term, 0, 3));
    }

    #[test]
    fn ignored_targets_are_plain_text() {
        for uri in ["file:///etc/passwd", "javascript:alert(1)", "ssh://host", "data:text/html,x", "relative/path"] {
            let term = term_with(3, 40, &format!("{}\r\n", osc8(uri, None, "text")));
            assert!(span_at(&term, 0, 1).is_none(), "{uri}");
            assert!(!has_link(&term, 0, 1), "{uri}");
        }
    }

    #[test]
    fn a_link_that_wraps_is_one_span() {
        // 20 columns: "0123456789 " + 30 characters of link text wrap over three rows.
        let text = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123";
        let term = term_with(5, 20, &format!("0123456789 {}\r\n", osc8("https://example.com/", None, text)));
        let first = span_at(&term, 0, 11).expect("first row");
        assert_eq!(first.text, text);
        assert_eq!((first.link.start, first.link.end), (Pos::new(0, 11), Pos::new(2, 0)));
        for (line, col) in [(0, 19), (1, 0), (1, 19)] {
            assert_eq!(span_at(&term, line, col).as_ref(), Some(&first), "({line}, {col})");
        }
        assert!(span_at(&term, 0, 10).is_none());
    }

    #[test]
    fn neighbouring_links_with_the_same_target_stay_apart_unless_they_share_an_id() {
        // Without an id every OSC 8 is its own link, even for the same target.
        let two = format!("{}{}\r\n", osc8("https://example.com/", None, "ab"), osc8("https://example.com/", None, "cd"));
        let term = term_with(2, 20, &two);
        assert_eq!(span_at(&term, 0, 0).unwrap().text, "ab");
        assert_eq!(span_at(&term, 0, 2).unwrap().text, "cd");
        // The same id and target: one link.
        let same = format!("{}{}\r\n", osc8("https://example.com/", Some("x"), "ab"), osc8("https://example.com/", Some("x"), "cd"));
        let term = term_with(2, 20, &same);
        assert_eq!(span_at(&term, 0, 0).unwrap().text, "abcd");
        assert_eq!(span_at(&term, 0, 3), span_at(&term, 0, 0));
        // Different ids with the same target: two links.
        let apart = format!("{}{}\r\n", osc8("https://example.com/", Some("x"), "ab"), osc8("https://example.com/", Some("y"), "cd"));
        let term = term_with(2, 20, &apart);
        assert_eq!(span_at(&term, 0, 0).unwrap().text, "ab");
        assert_eq!(span_at(&term, 0, 2).unwrap().text, "cd");
        // Different targets: two links.
        let other = format!("{}{}\r\n", osc8("https://example.com/", Some("x"), "ab"), osc8("https://example.org/", Some("x"), "cd"));
        let term = term_with(2, 20, &other);
        assert_eq!(span_at(&term, 0, 1).unwrap().link.url, "https://example.com/");
        assert_eq!(span_at(&term, 0, 2).unwrap().link.url, "https://example.org/");
    }

    #[test]
    fn wide_characters_belong_to_the_link_with_both_columns() {
        let term = term_with(2, 20, &format!("x{}y\r\n", osc8("https://example.com/", None, "\u{65e5}\u{672c}")));
        let span = span_at(&term, 0, 2).expect("second column of the first wide character");
        assert_eq!(span.text, "\u{65e5}\u{672c}");
        assert_eq!((span.link.start, span.link.end), (Pos::new(0, 1), Pos::new(0, 4)));
        assert!(span_at(&term, 0, 5).is_none());
    }

    #[test]
    fn the_visible_text_is_what_the_cells_show() {
        let term = term_with(2, 60, &format!("{}\r\n", osc8("https://evil.example/", None, "https://paypal.com")));
        let span = span_at(&term, 0, 0).unwrap();
        assert_eq!(span.text, "https://paypal.com");
        assert_eq!(decide(&span.text, &span.link.url), Verdict::Ask(Why::TextDiffers));
    }
}
