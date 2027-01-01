// SPDX-License-Identifier: GPL-3.0-or-later
//! Links that programs attach to their output (OSC 8: `ESC ] 8 ; params ; URI ST`
//! text `ESC ] 8 ; ; ST`).
//!
//! The terminal stores the link on the cells. Patina only ever looks at it to
//!
//! * underline text whose link is usable (it passes [`links::classify`], the same check
//!   plain URLs go through),
//! * show the real target while the pointer is over it, and
//! * open it on Ctrl+click, after the decision of [`decide`].
//!
//! Web links (http, https, ftp) and `mailto:` follow the rules below; `file://` (only on
//! this computer, and only opened from a local pane) and any other scheme (`ssh:`,
//! `vscode:`, …) always ask first and show the whole target. `javascript:`, `data:`,
//! `vbscript:`, relative or empty targets and targets over [`MAX_URI_BYTES`] are ignored:
//! not underlined, not clickable, treated as plain text. Programs cannot make Patina do
//! anything else: the `id=` parameter only groups the cells of one link.
//!
//! # When Patina asks before opening
//!
//! Three rules, all on the *target* and the *visible text* of the cells:
//!
//! 1. The text claims a host that is not the host of the target. The text is what the
//!    link's cells show, and also the whole word it is part of (see [`Span::word`]);
//!    touching cells with the same target count as one link, hidden cells (SGR 8, or
//!    drawn in their own background colour) as spaces.
//!    Every piece of the text counts (cut at white space, quotes, brackets and symbols
//!    outside ASCII, punctuation and symbols around it removed, characters that look
//!    like a full stop read as dots, see [`looks_like_dot`]): one that starts
//!    like a web address (`http://`, `https://`, `www.`, any `scheme://`), looks like a
//!    domain name (`name.tld`, the last label letters only), is a dotted-quad IPv4
//!    address or an `[IPv6]` literal. Hosts are compared in their ASCII (punycode) form,
//!    in lower case, without a leading `www.`, a trailing dot, port and user
//!    information (so `https://good.com@evil.com` is `evil.com`). A piece shaped like
//!    an e-mail address (`support@paypal.com`) claims its domain. If any claimed host
//!    differs from the target, Patina asks. Nothing else is compared: not the path,
//!    not the scheme. The first 4096 characters of the text are looked at.
//! 2. The host of the target is an internationalised name (a non-ASCII character,
//!    an `xn--` label or a `%` escape that a browser decodes), whatever the text says:
//!    look-alike characters are the classic trick, and a link that is honest about it
//!    can be confirmed once.
//! 3. The target has user information (`https://name@host/`): what stands before the
//!    `@` is not the host, and it is easily taken for it.
//!
//! A `mailto:` link follows rules 1 and 2 with the domains of its addresses as the target,
//! and when the text claims any host, every address must go to a claimed domain (no hidden
//! extra recipient). Its pill and question show the domains in their ASCII form.
//!
//! IP literals, ports and other targets open directly unless a rule applies. Plain
//! URLs found in the text (not sent by a program) go through the same rules with the
//! URL as its own text, so rules 2 and 3 apply to them; hidden cells end them.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::term::Term;

use crate::links::{self, Link};
use crate::search::{joined_cells, piece_containing, wraps, LineCell, Pos};
use crate::urlhost;

/// Longest target that is considered (bytes); a longer one is ignored.
pub const MAX_URI_BYTES: usize = 2048;
/// Most characters of the visible text that are kept for comparing and showing.
const MAX_TEXT_CHARS: usize = 4096;

/// Is the target of a hyperlink usable (see the module documentation)?
pub fn accept(uri: &str) -> bool {
    uri.len() <= MAX_URI_BYTES && links::classify(uri).is_ok()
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
    /// The target host contains non-ASCII characters (or is punycode, or percent-encoded).
    IdnHost,
    /// The target has user information (`https://name@host/`): what stands before the `@` is not the host.
    UserInfo,
    /// The visible text is longer than [`MAX_TEXT_CHARS`]: it cannot be checked to its end, so Patina
    /// asks rather than trust the part it did not read.
    LongText,
    /// A `file://` link: the file opens with its default program.
    File,
    /// Another scheme than http, https, ftp or mailto: handed to the program set up for it.
    Scheme,
}

/// Characters that separate the pieces of the visible text: white space, quotes, brackets (round, curly,
/// angle), pipes, commas and semicolons. `[` and `]` are handled apart (IPv6 literals).
fn is_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '(' | ')' | '{' | '}' | '<' | '>' | '"' | '\'' | '`' | ',' | ';' | '|' | '[' | ']' | '\u{201c}'..='\u{201f}' | '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201b}'
        )
}

/// What is cut off both ends of a piece of text: everything but letters and digits (a sentence
/// end, a colon, emphasis marks, an ellipsis, a dash, a trade mark sign, an arrow, a `%` or `@`).
/// A domain begins and ends with a letter or digit, so nothing glued to it hides its claim.
fn is_edge_punctuation(c: char) -> bool {
    !c.is_alphanumeric()
}

/// Characters that also cut the text into pieces when hosts are looked for: symbols and
/// punctuation outside ASCII (`…`, `—`, `→`, `™`, `·`). None is part of a host or of a URL
/// written out, so `paypal.com→login` claims `paypal.com`.
fn cuts_claims(c: char) -> bool {
    is_separator(c) || (!c.is_ascii() && !c.is_alphanumeric())
}

/// Characters a reader takes for a full stop in a name: those browsers read like `.`
/// ([`urlhost::is_browser_dot`]) and letters or marks that look just like one: the Lisu
/// tone mark U+A4F8 and the Syriac supralinear and sublinear full stops U+0701, U+0702.
fn looks_like_dot(c: char) -> bool {
    urlhost::is_browser_dot(c) || matches!(c, '\u{a4f8}' | '\u{0701}' | '\u{0702}')
}

/// The text with every [`looks_like_dot`] character as `.`.
fn dots_to_ascii(text: &str) -> String {
    text.chars()
        .map(|c| if looks_like_dot(c) { '.' } else { c })
        .collect()
}

/// Does the piece start like a web address (`http://`, `https://`, `www.`)?
fn starts_like_address(word: &str) -> bool {
    let lower = word.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("www.")
}

/// Is `host` a dotted-quad IPv4 address (four decimal numbers 0–255)?
fn is_ipv4(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() == 4
        && labels.iter().all(|label| {
            (1..=3).contains(&label.len())
                && label.bytes().all(|b| b.is_ascii_digit())
                && label.parse::<u16>().is_ok_and(|n| n <= 255)
        })
}

/// The parts of a piece of text that can be an address: from a `scheme://` on (the text before it is cut at
/// colons), otherwise the parts between colons (`Sign in:paypal.com`, `paypal.com:8080`).
fn candidates(piece: &str) -> Vec<&str> {
    let Some(at) = piece.find("://") else {
        return piece.split(':').collect();
    };
    let start = piece[..at]
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
        .map_or(0, |(index, c)| index + c.len_utf8());
    let mut found: Vec<&str> = piece[..start].split(':').collect();
    found.push(&piece[start..]);
    found
}

/// The IPv6 literals in `[...]` of the text, brackets included (`[::1]`, `[2001:db8::1]`).
fn ipv6_literals(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else { break };
        let inner = &after[..close];
        if inner.contains(':')
            && inner.len() <= 45
            && inner
                .chars()
                .all(|c| c.is_ascii_hexdigit() || matches!(c, ':' | '.'))
        {
            found.push(format!("[{}]", inner.to_ascii_lowercase()));
        }
        rest = &after[close + 1..];
    }
    found
}

/// Does the whole piece look like a domain name with an optional path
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
    if labels.len() < 2
        || labels
            .iter()
            .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
    {
        return false;
    }
    if !labels
        .iter()
        .all(|label| label.chars().all(|c| c.is_alphanumeric() || c == '-'))
    {
        return false;
    }
    let last = labels[labels.len() - 1];
    last.chars().count() >= 2
        && (last.chars().all(char::is_alphabetic) || last.to_ascii_lowercase().starts_with("xn--"))
}

/// The hosts that the visible text claims to be. Every piece of the text (cut at white space, quotes,
/// brackets and symbols outside ASCII, with everything but letters and digits removed from its ends,
/// `。` `．` `｡` read as `.`) that starts like a web address,
/// looks like a domain name (`name.tld`, the last label letters only) or is a dotted-quad IPv4 address
/// claims its host; so does every `[IPv6]` literal. At most [`MAX_TEXT_CHARS`] characters are looked at.
/// A file name such as `README.md` looks like a domain too (`.md` is a real top-level domain): that is
/// the price of not being fooled by `Log in at paypal.com`.
///
/// The domain of a piece shaped like an e-mail address (`help@paypal.com`, also in
/// `mailto:help@paypal.com`) is claimed too: writing the address itself is the most obvious
/// way to claim a recipient or a site.
pub fn claimed_hosts(text: &str) -> Vec<String> {
    let text = dots_to_ascii(&text.chars().take(MAX_TEXT_CHARS).collect::<String>());
    let mut hosts: Vec<String> = Vec::new();
    let mut claim = |host: Option<String>| {
        if let Some(host) = host.filter(|host| !hosts.contains(host)) {
            hosts.push(host);
        }
    };
    for piece in text.split(cuts_claims) {
        for candidate in candidates(piece) {
            let word = candidate.trim_matches(is_edge_punctuation);
            if word.is_empty() {
                continue;
            }
            let parts = urlhost::split(word);
            if starts_like_address(word)
                || !parts.prefix.is_empty()
                || looks_like_domain(word)
                || (parts.userinfo.is_empty() && is_ipv4(parts.host))
            {
                claim(urlhost::comparable_host(parts.host));
            } else if !parts.userinfo.is_empty()
                && (looks_like_domain(parts.host) || is_ipv4(parts.host))
            {
                // An address: `parts.host` is the domain after the last `@`.
                claim(urlhost::comparable_host(parts.host));
            }
        }
    }
    for literal in ipv6_literals(&text) {
        claim(Some(literal));
    }
    hosts
}

/// [`decide`] for a link whose own cells show `text` inside the visible word `word` (see
/// [`Span::word`]): a host claimed by either counts. Both are judged on their own, so text
/// glued to the link can add a claim but never hide one.
pub fn decide_in_word(text: &str, word: &str, uri: &str) -> Verdict {
    match decide(word, uri) {
        Verdict::Ask(why @ (Why::TextDiffers | Why::LongText | Why::Scheme)) => Verdict::Ask(why),
        _ => decide(text, uri),
    }
}

/// The decision for a link whose cells show `text` and whose target is `uri`.
pub fn decide(text: &str, uri: &str) -> Verdict {
    if uri.len() > MAX_URI_BYTES {
        return Verdict::Ignore;
    }
    match links::classify(uri) {
        Err(_) => Verdict::Ignore,
        Ok(links::Kind::Web) => decide_web(text, uri),
        Ok(links::Kind::Mail) => decide_mail(text, uri),
        Ok(links::Kind::File) => Verdict::Ask(Why::File),
        Ok(links::Kind::Other) => Verdict::Ask(Why::Scheme),
    }
}

/// The domains of the addresses of a `mailto:` link that passed [`links::classify`], as
/// written.
fn mail_domains(uri: &str) -> Vec<&str> {
    let after = uri.get("mailto:".len()..).unwrap_or_default();
    let addresses = after.split('?').next().unwrap_or_default();
    addresses
        .split(',')
        .filter_map(|address| address.rsplit_once('@'))
        .map(|(_, domain)| domain)
        .collect()
}

/// A `mailto:` link opens the mail program right away (nothing is sent), unless
///
/// * its text claims a host ([`claimed_hosts`], e-mail addresses included) that is none
///   of the addresses' domains, or claims some host while an address goes to a domain it does
///   not claim (a hidden extra recipient): it asks why ([`Why::TextDiffers`]), or
/// * a domain is an internationalised name ([`Why::IdnHost`]), whatever the text says, as for
///   a web link.
fn decide_mail(text: &str, uri: &str) -> Verdict {
    if text.chars().nth(MAX_TEXT_CHARS).is_some() {
        return Verdict::Ask(Why::LongText);
    }
    let written = mail_domains(uri);
    let Some(domains) = written
        .iter()
        .map(|domain| urlhost::comparable_host(domain))
        .collect::<Option<Vec<String>>>()
    else {
        return Verdict::Ignore;
    };
    let claimed = claimed_hosts(text);
    let foreign_claim = claimed.iter().any(|host| !domains.contains(host));
    let unclaimed_domain =
        !claimed.is_empty() && domains.iter().any(|domain| !claimed.contains(domain));
    if foreign_claim || unclaimed_domain {
        return Verdict::Ask(Why::TextDiffers);
    }
    if written.iter().any(|domain| urlhost::is_idn(domain)) {
        return Verdict::Ask(Why::IdnHost);
    }
    Verdict::Open
}

/// The ASCII (punycode) forms of the domains of a `mailto:` link, comma-separated, for the
/// question; empty for another target.
pub fn mail_hosts_shown(uri: &str) -> String {
    if links::classify(uri) != Ok(links::Kind::Mail) {
        return String::new();
    }
    let mut shown: Vec<String> = Vec::new();
    for domain in mail_domains(uri) {
        let domain = ascii_or_escaped(domain);
        if !shown.contains(&domain) {
            shown.push(domain);
        }
    }
    shown.join(", ")
}

/// A host in its ASCII form if it is internationalised (non-ASCII letters as `\u{…}` if that
/// fails), else as written; made printable.
fn ascii_or_escaped(host: &str) -> String {
    let shown = if urlhost::is_idn(host) {
        urlhost::ascii_host(host).unwrap_or_else(|| urlhost::printable_escaped(host))
    } else {
        host.to_owned()
    };
    urlhost::printable(&shown)
}

/// A `mailto:` target for display: every domain in its ASCII (punycode) form, as web hosts
/// are shown, the rest as written, made printable. Another target is only made printable.
pub fn target_shown(uri: &str) -> String {
    if links::classify(uri) != Ok(links::Kind::Mail) {
        return urlhost::printable(uri);
    }
    let after = &uri["mailto:".len()..];
    let (addresses, query) = match after.split_once('?') {
        Some((addresses, query)) => (addresses, Some(query)),
        None => (after, None),
    };
    let addresses: Vec<String> = addresses
        .split(',')
        .map(|address| match address.rsplit_once('@') {
            Some((local, domain)) => format!("{local}@{}", ascii_or_escaped(domain)),
            None => address.to_owned(),
        })
        .collect();
    let mut shown = format!("{}{}", &uri[..="mailto".len()], addresses.join(","));
    if let Some(query) = query {
        shown.push('?');
        shown.push_str(query);
    }
    urlhost::printable(&shown)
}

/// The rules of the module documentation for a web link.
fn decide_web(text: &str, uri: &str) -> Verdict {
    let host = urlhost::split(uri).host;
    let Some(target) = urlhost::comparable_host(host) else {
        return Verdict::Ignore;
    };
    if text.chars().nth(MAX_TEXT_CHARS).is_some() {
        return Verdict::Ask(Why::LongText);
    }
    if claimed_hosts(text).iter().any(|claimed| *claimed != target) {
        return Verdict::Ask(Why::TextDiffers);
    }
    if urlhost::is_idn(host) {
        return Verdict::Ask(Why::IdnHost);
    }
    if !urlhost::split(uri).userinfo.is_empty() {
        return Verdict::Ask(Why::UserInfo);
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
    /// The visible text (trimmed; at most [`MAX_TEXT_CHARS`] characters and one more that marks a
    /// longer text, see [`Why::LongText`]).
    pub text: String,
    /// The visible word the link is part of: its text with what is glued to it on either
    /// side up to the next separator (white space, quotes, brackets, ...), at most
    /// [`MAX_WORD_EXTRA`] cells each way. `paypal` as a link followed by plain `.com` reads
    /// as `paypal.com`, and so it is judged.
    pub word: String,
    /// The link goes on beyond the part of a very long line that was read (a logical line
    /// is read in pieces of [`crate::search::MAX_JOINED_CELLS`] cells): its text was not
    /// seen to the end, so a click asks ([`Why::LongText`]).
    pub cut: bool,
}

impl Span {
    /// What a Ctrl+click on this link does ([`decide_in_word`], and asking for a cut link).
    pub fn verdict(&self) -> Verdict {
        decide_link(&self.text, &self.word, &self.link.url, self.cut)
    }
}

/// [`decide_in_word`] for a link that may be `cut` (see [`Span::cut`]): an unusable target is
/// still ignored and a differing text still named; otherwise a cut link always asks.
pub fn decide_link(text: &str, word: &str, uri: &str, cut: bool) -> Verdict {
    match decide_in_word(text, word, uri) {
        Verdict::Open | Verdict::Ask(Why::IdnHost | Why::UserInfo) if cut => {
            Verdict::Ask(Why::LongText)
        }
        verdict => verdict,
    }
}

/// Most cells on each side of a link that are taken into its [`Span::word`].
const MAX_WORD_EXTRA: usize = 256;

/// The cell range of a [`LineCell`]'s hyperlink in `row`.
fn cell_link(grid: &alacritty_terminal::grid::Grid<Cell>, cell: &LineCell) -> Option<Hyperlink> {
    usable(&grid[Line(cell.line)][Column(cell.col)])
}

/// The usable hyperlink under the cell (`line`, `col`), found over the whole logical
/// line, so a link that wraps over several rows is one span. Touching cells with the same
/// target are one link whatever their `id` says: a program could otherwise cut one text into
/// many links (one per character) so that no piece claims a host. Hidden cells (SGR 8, or
/// drawn in their own background colour, see [`crate::search::not_shown`]) read as spaces,
/// as they look.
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
    let index = cells
        .iter()
        .position(|cell| cell.first() <= at && at <= cell.last())?;
    let link = cell_link(grid, &cells[index])?;
    // The same target as the accepted link is usable too: compare the text only (checking
    // every cell of a long run again made a hover on it slow).
    let same = |cell: &LineCell| {
        grid[Line(cell.line)][Column(cell.col)]
            .hyperlink()
            .is_some_and(|other| other.uri() == link.uri())
    };
    let mut start = index;
    while start > 0 && same(&cells[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end + 1 < cells.len() && same(&cells[end + 1]) {
        end += 1;
    }
    let glued = |cell: &LineCell| !is_separator(cell.c);
    let mut from = start;
    while from > 0 && start - from < MAX_WORD_EXTRA && glued(&cells[from - 1]) {
        from -= 1;
    }
    let mut to = end;
    while to + 1 < cells.len() && to - end < MAX_WORD_EXTRA && glued(&cells[to + 1]) {
        to += 1;
    }
    // One character more than the cap is kept, so a longer text is still known to be longer.
    let text_of = |range: &[LineCell]| -> String {
        let text: String = range
            .iter()
            .map(|cell| cell.c)
            .skip_while(|c| c.is_whitespace())
            .take(MAX_TEXT_CHARS + 1)
            .collect();
        text.trim_end().to_owned()
    };
    // The piece is part of a longer logical line: a link touching its cut edge goes on.
    let cut_before = start == 0 && first > grid.topmost_line().0 && wraps(grid, first - 1);
    let cut_after = end + 1 == cells.len() && last < grid.bottommost_line().0 && wraps(grid, last);
    Some(Span {
        link: Link {
            start: cells[start].first(),
            end: cells[end].last(),
            url: link.uri().to_owned(),
        },
        text: text_of(&cells[start..=end]),
        word: text_of(&cells[from..=to]),
        cut: cut_before || cut_after,
    })
}

/// Is there a usable hyperlink on this cell? (Cheap: no allocation, no scanning.)
pub fn has_link<T>(term: &Term<T>, line: i32, col: usize) -> bool {
    let grid = term.grid();
    line >= grid.topmost_line().0
        && line <= grid.bottommost_line().0
        && col < grid.columns()
        && usable(&grid[Line(line)][Column(col)]).is_some()
}

// ---------------------------------------------------------------------------
// What the hover shows
// ---------------------------------------------------------------------------

/// The text of the hover pill: the real target, shortened in the middle, with an
/// internationalised host (or mail domain) in its punycode form.
pub fn pill_text(uri: &str, max_chars: usize) -> String {
    if links::classify(uri) == Ok(links::Kind::Web) {
        urlhost::display_url_short(uri, max_chars)
    } else {
        // No host to keep whole: the target, shortened in the middle.
        urlhost::truncate_middle(&target_shown(uri), max_chars)
    }
}

/// Which side of the pane the pill sits on: bottom left, unless the pointer is in
/// that corner (the pill would hide what it points at), then bottom right.
pub fn pill_on_left(
    pointer_x: f32,
    pointer_y: f32,
    pane_width: f32,
    pane_height: f32,
    pill_width: f32,
    pill_height: f32,
) -> bool {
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
            ("data:text/html,x", false),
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
    fn other_schemes_ask_and_forbidden_ones_are_ignored() {
        use Verdict::*;
        let table: &[(&str, &str, Verdict)] = &[
            // ftp is a web link: the same rules as https.
            ("ftp.example.org", "ftp://ftp.example.org/pub/", Open),
            ("paypal.com", "ftp://evil.example/", Ask(Why::TextDiffers)),
            // mailto opens the mail program, unless its text names another host.
            ("mailto:help@example.org", "mailto:help@example.org", Open),
            ("Write to us", "mailto:help@example.org?subject=Hi", Open),
            ("help@example.org", "mailto:help@example.org", Open),
            (
                "support at paypal.com",
                "mailto:x@evil.example",
                Ask(Why::TextDiffers),
            ),
            ("mail", "mailto:a@example.org?bcc=evil@example.org", Ignore),
            // file:// and other schemes always ask; what they show does not matter.
            ("hosts", "file:///etc/hosts", Ask(Why::File)),
            ("file:///etc/hosts", "file:///etc/hosts", Ask(Why::File)),
            ("x", "file://elsewhere.example/etc/hosts", Ignore),
            ("host", "ssh://host", Ask(Why::Scheme)),
            (
                "main.rs:12",
                "vscode://file/src/main.rs:12",
                Ask(Why::Scheme),
            ),
            // Never, whatever the text.
            ("x", "javascript:alert(1)", Ignore),
            ("x", "data:text/html,x", Ignore),
            ("x", "vbscript:x", Ignore),
        ];
        for (text, uri, expected) in table {
            assert_eq!(decide(text, uri), *expected, "{text:?} -> {uri:?}");
            assert_eq!(accept(uri), *expected != Ignore, "{uri:?}");
        }
        // Text glued to a mail link can add a claim.
        assert_eq!(
            decide_in_word("us", "paypal.com/us", "mailto:a@evil.example"),
            Ask(Why::TextDiffers)
        );
        // A cut link of another scheme still asks for its own reason.
        assert_eq!(decide_link("x", "x", "ssh://host", true), Ask(Why::Scheme));
        assert_eq!(
            decide_link("x", "x", "mailto:a@example.org", true),
            Ask(Why::LongText)
        );
    }

    #[test]
    fn a_mail_link_whose_text_shows_another_address_asks() {
        use Verdict::*;
        let table: &[(&str, &str, Verdict)] = &[
            // The address itself, written out, is the most obvious claim.
            (
                "support@yourbank.com",
                "mailto:support@evil.example",
                Ask(Why::TextDiffers),
            ),
            (
                "mailto:support@yourbank.com",
                "mailto:support@evil.example",
                Ask(Why::TextDiffers),
            ),
            (
                "Mail <support@yourbank.com>.",
                "mailto:support@evil.example",
                Ask(Why::TextDiffers),
            ),
            (
                "help@paypal.com",
                "mailto:help@p\u{430}ypal.com",
                Ask(Why::TextDiffers),
            ),
            (
                "x@192.0.2.1",
                "mailto:x@198.51.100.1",
                Ask(Why::TextDiffers),
            ),
            // A recipient the text does not show.
            (
                "a@good.example",
                "mailto:a@good.example,b@evil.example",
                Ask(Why::TextDiffers),
            ),
            // The same domain, in any case, with www. or a trailing dot: no question.
            ("support@yourbank.com", "mailto:support@yourbank.com", Open),
            ("Support@YourBank.COM.", "mailto:support@yourbank.com", Open),
            (
                "mailto:help@example.org",
                "mailto:help@example.org?subject=Hi",
                Open,
            ),
            (
                "a@good.example, b@other.example",
                "mailto:a@good.example,b@other.example",
                Open,
            ),
            // A text without an address or host shows the target in the pill only.
            ("Contact us", "mailto:help@example.org", Open),
            ("@maintainer", "mailto:help@example.org", Open),
        ];
        for (text, uri, expected) in table {
            assert_eq!(decide(text, uri), *expected, "{text:?} -> {uri:?}");
        }
        // The word around the link counts as well.
        assert_eq!(
            decide_in_word(
                "write",
                "write:support@yourbank.com",
                "mailto:a@evil.example"
            ),
            Ask(Why::TextDiffers)
        );
        assert_eq!(
            claimed_hosts("mail help@PayPal.com or ops@[::1] now"),
            ["paypal.com", "[::1]"]
        );
        assert_eq!(claimed_hosts("help@paypal.com"), ["paypal.com"]);
    }

    #[test]
    fn a_web_link_whose_text_shows_an_address_of_another_domain_asks() {
        use Verdict::*;
        let table: &[(&str, &str, Verdict)] = &[
            (
                "support@paypal.com",
                "https://evil.example/",
                Ask(Why::TextDiffers),
            ),
            (
                "Mail support@paypal.com",
                "https://evil.example/contact",
                Ask(Why::TextDiffers),
            ),
            (
                "mailto:support@paypal.com",
                "https://evil.example/",
                Ask(Why::TextDiffers),
            ),
            (
                "x@192.0.2.1",
                "https://198.51.100.1/",
                Ask(Why::TextDiffers),
            ),
            // The same domain, and texts that only look a little like an address, open.
            ("support@paypal.com", "https://www.paypal.com/help", Open),
            (
                "https://example.org/user@host",
                "https://example.org/user@host",
                Open,
            ),
            (
                "https://example.org/~a/b@c.d",
                "https://example.org/~a/b@c.d",
                Open,
            ),
            (
                "git@github.com:org/repo.git",
                "https://github.com/org/repo",
                Open,
            ),
            (
                "lodash@4.17.21",
                "https://www.npmjs.com/package/lodash",
                Open,
            ),
            ("image@sha256:0a1b2c", "https://hub.docker.com/", Open),
            ("user@localhost", "https://example.com/", Open),
            (
                "@types/node",
                "https://www.npmjs.com/package/@types/node",
                Open,
            ),
            // A file name looks like a domain, as `README.md` does (the known price).
            (
                "icon@2x.png",
                "https://example.com/icon@2x.png",
                Ask(Why::TextDiffers),
            ),
        ];
        for (text, uri, expected) in table {
            assert_eq!(decide(text, uri), *expected, "{text:?} -> {uri:?}");
        }
        // The word around the link counts as well; glued text cannot hide the claim.
        assert_eq!(
            decide_in_word("support", "support@paypal.com", "https://evil.example/"),
            Ask(Why::TextDiffers)
        );
        // A plain URL with an address in its path is its own text: it opens.
        assert_eq!(
            decide_link(
                "https://example.org/user@host",
                "https://example.org/user@host",
                "https://example.org/user@host",
                false
            ),
            Open
        );
    }

    #[test]
    fn a_mail_link_to_an_internationalised_domain_asks() {
        for (text, uri) in [
            ("Contact us", "mailto:help@p\u{430}ypal.com"),
            ("p\u{430}ypal.com", "mailto:help@p\u{430}ypal.com"),
            ("Contact us", "mailto:help@xn--pypal-4ve.com"),
            ("a@example.org", "mailto:a@example.org,b@\u{430}pple.com"),
        ] {
            let verdict = decide(text, uri);
            assert!(
                matches!(verdict, Verdict::Ask(Why::IdnHost | Why::TextDiffers)),
                "{text:?} -> {uri:?}: {verdict:?}"
            );
        }
        assert_eq!(
            decide("Contact us", "mailto:help@p\u{430}ypal.com"),
            Verdict::Ask(Why::IdnHost)
        );
        // The pill shows the domain in its ASCII form, as for web hosts.
        assert_eq!(
            pill_text("mailto:help@p\u{430}ypal.com?subject=Hi", 80),
            "mailto:help@xn--pypal-4ve.com?subject=Hi"
        );
        assert_eq!(
            target_shown("MAILTO:a@example.org,b@\u{430}pple.com"),
            "MAILTO:a@example.org,b@xn--pple-43d.com"
        );
        assert_eq!(
            mail_hosts_shown("mailto:a@p\u{430}ypal.com,b@p\u{430}ypal.com,c@example.org"),
            "xn--pypal-4ve.com, example.org"
        );
        assert_eq!(mail_hosts_shown("https://example.org/"), "");
        assert_eq!(target_shown("ssh://h\u{202e}x"), "ssh://h\\u{202e}x");
    }

    #[test]
    fn program_links_of_other_schemes_are_underlined_and_ask() {
        let term = term_with(3, 40, &format!("{}\r\n", osc8("ssh://host", None, "text")));
        let span = span_at(&term, 0, 1).expect("a link");
        assert_eq!(span.link.url, "ssh://host");
        assert_eq!(span.verdict(), Verdict::Ask(Why::Scheme));
        let term = term_with(
            3,
            40,
            &format!("{}\r\n", osc8("file:///etc/hosts", None, "hosts")),
        );
        assert_eq!(
            span_at(&term, 0, 1).unwrap().verdict(),
            Verdict::Ask(Why::File)
        );
    }

    #[test]
    fn the_pill_shows_targets_without_a_host_whole() {
        assert_eq!(
            pill_text("mailto:a@example.org", 80),
            "mailto:a@example.org"
        );
        assert_eq!(pill_text("file:///etc/hosts", 80), "file:///etc/hosts");
        assert!(pill_text(&format!("ssh://host/{}", "a".repeat(200)), 40).contains('\u{2026}'));
    }

    #[test]
    fn targets_over_the_byte_limit_are_ignored() {
        let long = format!("https://example.org/{}", "a".repeat(MAX_URI_BYTES));
        assert!(!accept(&long));
        let fits = format!(
            "https://example.org/{}",
            "a".repeat(MAX_URI_BYTES - "https://example.org/".len())
        );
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
            (
                "https://paypal.com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("paypal.com", "https://evil.example/", Ask(TextDiffers)),
            (
                "www.paypal.com/login",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "Visit https://paypal.com now",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "https://example.com",
                "https://example.com.evil.example/",
                Ask(TextDiffers),
            ),
            (
                "https://example.com",
                "https://sub.example.com/",
                Ask(TextDiffers),
            ),
            ("example.com", "https://notexample.com/", Ask(TextDiffers)),
            (
                "https://example.com/",
                "http://example.org/",
                Ask(TextDiffers),
            ),
            (
                "README.md",
                "https://github.com/x/README.md",
                Ask(TextDiffers),
            ),
            (
                "https://a.com and https://b.com",
                "https://a.com/",
                Ask(TextDiffers),
            ),
            // User information tricks: the real host is after the @.
            // (A target with user information always asks: see "has a user name" below.)
            (
                "https://good.com@evil.com",
                "https://good.com@evil.com/",
                Ask(UserInfo),
            ),
            (
                "https://good.com",
                "https://good.com@evil.com/",
                Ask(TextDiffers),
            ),
            (
                "https://good.com",
                "https://evil.com@good.com/",
                Ask(UserInfo),
            ),
            ("https://good.com", "https://good.com\\@evil.com/", Open),
            // IP literals: only the text matters.
            ("click", "http://192.168.0.1/", Open),
            // A bare IP address is not read as a domain name in the text; the same address is honest anyway.
            ("192.168.0.1", "http://192.168.0.1/x", Open),
            (
                "http://192.168.0.2/",
                "http://192.168.0.1/x",
                Ask(TextDiffers),
            ),
            ("https://paypal.com", "http://[::1]/", Ask(TextDiffers)),
            // Internationalised hosts always ask.
            ("click", "https://аррӏе.com/", Ask(IdnHost)),
            ("click", "https://xn--80ak6aa92e.com/", Ask(IdnHost)),
            ("bücher.de", "https://xn--bcher-kva.de/", Ask(IdnHost)),
            ("apple.com", "https://аррӏе.com/", Ask(TextDiffers)),
            ("https://аррӏе.com", "https://аррӏе.com/", Ask(IdnHost)),
            // A claim anywhere in a sentence, with punctuation around it.
            (
                "Log in at paypal.com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "Log in at paypal.com.",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("paypal.com!", "https://evil.example/", Ask(TextDiffers)),
            ("(paypal.com)", "https://evil.example/", Ask(TextDiffers)),
            // Symbols outside ASCII glued to it, at either end or between words.
            (
                "Log in at paypal.com\u{2026}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal.com\u{2014}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal.com\u{2122}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal.com\u{ae}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "\u{2192}paypal.com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "\u{2713} paypal.com\u{2713}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal.com\u{1f512}",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal.com\u{2192}login",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("paypal.com\u{2026}", "https://paypal.com/", Open),
            // ASCII glued to its end that a program can hide: `%`, `@`, `/`.
            ("paypal.com%", "https://evil.example/", Ask(TextDiffers)),
            ("paypal.com@", "https://evil.example/", Ask(TextDiffers)),
            ("paypal.com//", "https://evil.example/", Ask(TextDiffers)),
            (
                "paypal.com, bank.example",
                "https://paypal.com/",
                Ask(TextDiffers),
            ),
            (
                "see \"paypal.com\"; thanks",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "Go to <paypal.com/login>",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "Sign in: paypal.com/login?x=1",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "Sign in:paypal.com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "ftp://paypal.com/x",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("Log in at paypal.com", "https://paypal.com/", Open),
            (
                "Log in at paypal.com or www.paypal.com.",
                "https://paypal.com/",
                Open,
            ),
            // The ideographic, fullwidth and halfwidth full stops are dots.
            (
                "paypal\u{3002}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal\u{ff0e}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal\u{ff61}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "https://paypal\u{3002}com/",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("paypal\u{3002}com", "https://paypal.com/", Open),
            // Other characters that look like a full stop.
            (
                "paypal\u{2024}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal\u{fe52}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal\u{a4f8}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            (
                "paypal\u{0702}com",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            // A bare IP address is a claim too.
            ("8.8.8.8", "https://evil.example/", Ask(TextDiffers)),
            (
                "Server 8.8.8.8:443 ok",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("8.8.8.8", "http://8.8.8.8/", Open),
            ("[2001:db8::1]", "https://evil.example/", Ask(TextDiffers)),
            (
                "Go to [2001:db8::1]:8080/x",
                "https://evil.example/",
                Ask(TextDiffers),
            ),
            ("[2001:db8::1]", "http://[2001:db8::1]/", Open),
            ("(8.8.8.8)", "https://evil.example/", Ask(TextDiffers)),
            // Not host names: version numbers, numbers, lists, short words.
            ("1.2.3", "https://example.com/", Open),
            (
                "version 1.2.3-beta.1 released",
                "https://example.com/",
                Open,
            ),
            ("300.1.1.1", "https://example.com/", Open),
            ("1.2.3.4.5", "https://example.com/", Open),
            ("3.14 and 2.71", "https://example.com/", Open),
            ("e.g. this, i.e. that", "https://example.com/", Open),
            ("a.b", "https://example.com/", Open),
            ("user@paypal.com", "https://example.com/", Ask(TextDiffers)),
            ("[1, 2, 3]", "https://example.com/", Open),
            ("[ok]", "https://example.com/", Open),
            // User information in the target always asks (the text does not matter, a differing one comes first).
            ("click", "https://paypal.com:x@evil.example/", Ask(UserInfo)),
            ("click", "https://user@example.com/", Ask(UserInfo)),
            ("example.com", "https://user:pw@example.com/", Ask(UserInfo)),
            ("click", "https://@example.com/", Ignore),
            // Percent-encoded host names are decoded by browsers: treated like non-ASCII names.
            ("click", "https://a%D0%B0pple.com/", Ask(IdnHost)),
            ("apple.com", "https://a%D0%B0pple.com/", Ask(TextDiffers)),
            ("click", "https://ex%61mple.com/", Ask(IdnHost)),
            // An escape that does not decode makes the host unusable (browsers refuse it).
            ("click", "https://a%zz.com/", Ignore),
            ("click", "https://%D0%B0pple.com/", Ignore),
            // Not usable at all.
            (
                "https://example.com",
                "file://elsewhere.example/etc/passwd",
                Ignore,
            ),
            ("click", "javascript:alert(1)", Ignore),
            ("click", "ssh://example.com/\u{7}", Ignore),
            ("click", "", Ignore),
            ("click", "https://example.com/\n", Ignore),
        ];
        for &(text, uri, expected) in table {
            assert_eq!(decide(text, uri), expected, "text {text:?}, target {uri:?}");
        }
    }

    #[test]
    fn uppercase_trailing_dot_and_ports_do_not_matter() {
        assert_eq!(
            decide("EXAMPLE.COM", "https://example.com:8443/"),
            Verdict::Open
        );
        assert_eq!(
            decide("example.com.", "https://EXAMPLE.com./"),
            Verdict::Open
        );
        assert_eq!(
            decide("https://example.com:1/", "https://example.com:2/"),
            Verdict::Open
        );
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
        assert_eq!(claimed_hosts("user@example.com"), ["example.com"]);
        assert!(!looks_like_domain("1.2.3"));
        assert!(!looks_like_domain(""));
    }

    #[test]
    fn a_claim_beyond_the_old_limit_is_still_seen() {
        let padded = format!("{} Log in at paypal.com", "word ".repeat(300));
        assert!(padded.chars().count() > 512 && padded.chars().count() < MAX_TEXT_CHARS);
        assert_eq!(
            decide(&padded, "https://evil.example/"),
            Verdict::Ask(Why::TextDiffers)
        );
        assert_eq!(decide(&padded, "https://paypal.com/"), Verdict::Open);
        // Text beyond the limit cannot be checked to its end: Patina asks (fails closed).
        let huge = format!("{} paypal.com", "x ".repeat(MAX_TEXT_CHARS));
        assert_eq!(
            decide(&huge, "https://evil.example/"),
            Verdict::Ask(Why::LongText)
        );
        assert_eq!(
            decide(&huge, "https://paypal.com/"),
            Verdict::Ask(Why::LongText)
        );
        let at_cap = "x".repeat(MAX_TEXT_CHARS);
        assert_eq!(decide(&at_cap, "https://evil.example/"), Verdict::Open);
        let over = "x".repeat(MAX_TEXT_CHARS + 1);
        assert_eq!(
            decide(&over, "https://evil.example/"),
            Verdict::Ask(Why::LongText)
        );
        // A long word around a short link text asks too.
        assert_eq!(
            decide_in_word("x", &over, "https://evil.example/"),
            Verdict::Ask(Why::LongText)
        );
        // An unusable target is still ignored, however long the text.
        assert_eq!(decide(&over, "javascript:alert(1)"), Verdict::Ignore);
        // Many pieces are fine.
        let many = "a.b ".repeat(MAX_TEXT_CHARS / 4);
        assert_eq!(decide(&many, "https://evil.example/"), Verdict::Open);
    }

    #[test]
    fn claimed_hosts_lists_every_claim_once() {
        assert_eq!(
            claimed_hosts("paypal.com https://www.paypal.com 8.8.8.8 [::1] paypal.com"),
            ["paypal.com", "8.8.8.8", "[::1]"]
        );
        assert_eq!(
            claimed_hosts("see https://good.com@evil.com now"),
            ["evil.com"]
        );
        assert!(claimed_hosts("nothing here, 1.2.3").is_empty());
    }

    // ---- the hover text ----

    #[test]
    fn the_pill_shows_the_real_target_made_safe() {
        assert_eq!(
            pill_text("https://example.com/a", 80),
            "https://example.com/a"
        );
        assert_eq!(
            pill_text("https://аррӏе.com/login", 80),
            "https://xn--80ak6aa92e.com/login"
        );
        let long = format!("https://example.com/{}", "x".repeat(300));
        let shown = pill_text(&long, 50);
        assert_eq!(shown.chars().count(), 50);
        assert!(shown.starts_with("https://example.com/") && shown.contains('…'));
    }

    /// The host is the part that matters: it is never cut out, whatever comes before or after it.
    #[test]
    fn the_pill_never_hides_the_real_host() {
        let tricky = format!("https://paypal.com:{}@evil.example/login", "a".repeat(120));
        for max in [8, 20, 30, 50, 100] {
            let shown = pill_text(&tricky, max);
            assert!(shown.contains("evil.example") || max < 28, "{max}: {shown}");
            assert!(
                !shown.contains("paypal.com"),
                "{max}: user information is not shown: {shown}"
            );
        }
        assert_eq!(
            pill_text("https://user@evil.example:8443/a", 80),
            "https://…@evil.example:8443/a"
        );
        // A path that is too long gives way, not the host.
        let long_path = format!("https://evil.example/{}", "p".repeat(200));
        let shown = pill_text(&long_path, 40);
        assert!(
            shown.starts_with("https://evil.example/") && shown.chars().count() <= 40,
            "{shown}"
        );
        // A host longer than the room loses its start.
        let long_host = format!("https://{}.example.com/", "sub".repeat(40));
        let shown = pill_text(&long_host, 30);
        assert!(
            shown.starts_with("https://…") && shown.ends_with("example.com"),
            "{shown}"
        );
        assert!(shown.chars().count() <= 30);
        // Percent-encoded and internationalised hosts are shown decoded, in punycode.
        assert_eq!(
            pill_text("https://a%D0%B0pple.com/x", 80),
            "https://xn--apple-4ve.com/x"
        );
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
        let term = term_with(
            3,
            40,
            &format!(
                "see {} ok\r\n",
                osc8("https://example.com/a", None, "the docs")
            ),
        );
        let span = span_at(&term, 0, 4).expect("link at its first cell");
        assert_eq!(span.link.url, "https://example.com/a");
        assert_eq!(span.text, "the docs");
        assert_eq!(
            (span.link.start, span.link.end),
            (Pos::new(0, 4), Pos::new(0, 11))
        );
        assert_eq!(span_at(&term, 0, 11).as_ref(), Some(&span));
        assert!(span_at(&term, 0, 3).is_none());
        assert!(span_at(&term, 0, 12).is_none());
        assert!(span_at(&term, 1, 4).is_none());
        assert!(span_at(&term, 99, 4).is_none());
        assert!(has_link(&term, 0, 4) && !has_link(&term, 0, 3));
    }

    #[test]
    fn ignored_targets_are_plain_text() {
        for uri in [
            "file://elsewhere.example/etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "relative/path",
        ] {
            let term = term_with(3, 40, &format!("{}\r\n", osc8(uri, None, "text")));
            assert!(span_at(&term, 0, 1).is_none(), "{uri}");
            assert!(!has_link(&term, 0, 1), "{uri}");
        }
    }

    #[test]
    fn a_link_that_wraps_is_one_span() {
        // 20 columns: "0123456789 " + 30 characters of link text wrap over three rows.
        let text = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123";
        let term = term_with(
            5,
            20,
            &format!(
                "0123456789 {}\r\n",
                osc8("https://example.com/", None, text)
            ),
        );
        let first = span_at(&term, 0, 11).expect("first row");
        assert_eq!(first.text, text);
        assert_eq!(
            (first.link.start, first.link.end),
            (Pos::new(0, 11), Pos::new(2, 0))
        );
        for (line, col) in [(0, 19), (1, 0), (1, 19)] {
            assert_eq!(
                span_at(&term, line, col).as_ref(),
                Some(&first),
                "({line}, {col})"
            );
        }
        assert!(span_at(&term, 0, 10).is_none());
    }

    #[test]
    fn a_link_text_longer_than_the_cap_is_kept_one_over_so_the_click_asks() {
        // 80 columns x 60 rows: a link text of 4200 characters wraps over 53 rows, more than
        // one piece of a logical line (51 rows of 80 cells). Read from either piece the link
        // goes on beyond it: a click asks, and the claim in the first piece is not lost.
        let text = format!("paypal.com {}", "y".repeat(4189));
        let term = term_with(
            60,
            80,
            &format!("{}\r\n", osc8("https://evil.example/", None, &text)),
        );
        let first = span_at(&term, 0, 0).expect("link");
        assert!(first.cut);
        assert_eq!(first.verdict(), Verdict::Ask(Why::TextDiffers));
        let second = span_at(&term, 52, 0).expect("link in the second piece");
        assert!(second.cut && !second.text.contains("paypal"));
        assert_eq!(second.verdict(), Verdict::Ask(Why::LongText));
        // The same link to the host it claims still asks from the second piece.
        let term = term_with(
            60,
            80,
            &format!("{}\r\n", osc8("https://paypal.com/", None, &text)),
        );
        assert_eq!(
            span_at(&term, 52, 0).expect("link").verdict(),
            Verdict::Ask(Why::LongText)
        );
        // A short link is not cut.
        let term = term_with(
            3,
            40,
            &format!("{}\r\n", osc8("https://evil.example/", None, "x")),
        );
        let span = span_at(&term, 0, 0).expect("link");
        assert!(!span.cut);
        assert_eq!(span.verdict(), Verdict::Open);
        assert_eq!(
            decide_link("x", "x", "javascript:alert(1)", true),
            Verdict::Ignore
        );
        // Leading blanks are trimmed (one piece of 51 rows, not cut).
        let padded = format!("{}paypal.com", " ".repeat(4000));
        let term = term_with(
            60,
            80,
            &format!("{}\r\n", osc8("https://evil.example/", None, &padded)),
        );
        let span = span_at(&term, 0, 0).expect("link");
        assert!(!span.cut);
        assert_eq!(span.text, "paypal.com");
        assert_eq!(
            decide(&span.text, &span.link.url),
            Verdict::Ask(Why::TextDiffers)
        );
    }

    #[test]
    fn neighbouring_links_with_the_same_target_are_one_link_whatever_their_id() {
        for (first, second) in [(None, None), (Some("x"), Some("x")), (Some("x"), Some("y"))] {
            let two = format!(
                "{}{}\r\n",
                osc8("https://example.com/", first, "ab"),
                osc8("https://example.com/", second, "cd")
            );
            let term = term_with(2, 20, &two);
            let span = span_at(&term, 0, 0).unwrap();
            assert_eq!((span.text.as_str(), span.word.as_str()), ("abcd", "abcd"));
            assert_eq!(span_at(&term, 0, 3), Some(span), "{first:?} {second:?}");
        }
        // Different targets: two links, but they share the word they are part of.
        let other = format!(
            "{}{}\r\n",
            osc8("https://example.com/", Some("x"), "ab"),
            osc8("https://example.org/", Some("x"), "cd")
        );
        let term = term_with(2, 20, &other);
        let span = span_at(&term, 0, 1).unwrap();
        assert_eq!(span.link.url, "https://example.com/");
        assert_eq!((span.text.as_str(), span.word.as_str()), ("ab", "abcd"));
        assert_eq!(
            span_at(&term, 0, 2).unwrap().link.url,
            "https://example.org/"
        );
    }

    /// A program cannot get past the question by cutting the text into pieces.
    #[test]
    fn a_text_cut_into_links_is_judged_as_it_is_seen() {
        let evil = "https://evil.example/";
        fn asks<T>(term: &Term<T>, col: usize) -> Verdict {
            let span = span_at(term, 0, col).unwrap();
            decide_in_word(&span.text, &span.word, &span.link.url)
        }
        // One link per character, each with its own (automatic) id.
        let per_char: String = "paypal.com"
            .chars()
            .map(|c| osc8(evil, None, &c.to_string()))
            .collect();
        let term = term_with(2, 40, &format!("{per_char}\r\n"));
        for col in 0..10 {
            assert_eq!(
                asks(&term, col),
                Verdict::Ask(Why::TextDiffers),
                "col {col}"
            );
        }
        // `paypal` and `.com` as two links to the same or to different evil targets.
        for second in [evil, "https://other.example/"] {
            let split = format!(
                "Log in at {}{} now\r\n",
                osc8(evil, None, "paypal"),
                osc8(second, None, ".com")
            );
            let term = term_with(2, 40, &split);
            for col in 10..20 {
                assert_eq!(
                    asks(&term, col),
                    Verdict::Ask(Why::TextDiffers),
                    "col {col}"
                );
            }
        }
        // `paypal` as a link, `.com` as plain text.
        let glued = format!("{}.com\r\n", osc8(evil, None, "paypal"));
        let term = term_with(2, 40, &glued);
        assert_eq!(span_at(&term, 0, 0).unwrap().word, "paypal.com");
        assert_eq!(asks(&term, 0), Verdict::Ask(Why::TextDiffers));
        // Text glued to an honest link that is no address keeps it honest.
        let honest = format!("({})\r\n", osc8("https://example.com/", None, "docs"));
        let term = term_with(2, 40, &honest);
        assert_eq!(asks(&term, 1), Verdict::Open);
    }

    #[test]
    fn hidden_cells_are_not_part_of_the_text() {
        // `paypal.com` with a hidden `1` behind it looks like `paypal.com `.
        let hidden = format!(
            "{}\r\n",
            osc8("https://evil.example/", None, "paypal.com\x1b[8m1\x1b[28m")
        );
        let term = term_with(2, 40, &hidden);
        let span = span_at(&term, 0, 0).unwrap();
        assert_eq!(span.text, "paypal.com");
        assert_eq!(
            decide_in_word(&span.text, &span.word, &span.link.url),
            Verdict::Ask(Why::TextDiffers)
        );
    }

    #[test]
    fn cells_in_their_own_background_colour_are_not_part_of_the_text() {
        let evil = "https://evil.example/";
        let verdict = |input: &str| {
            let term = term_with(2, 40, &format!("{input}\r\n"));
            let span = span_at(&term, 0, 0).unwrap();
            (span.text.clone(), span.verdict())
        };
        // `paypal.com` with a `%` behind it in black on black (named, indexed, true colour)
        // looks like `paypal.com `.
        for hide in [
            "\x1b[30;40m",
            "\x1b[38;5;16;48;5;16m",
            "\x1b[38;2;1;2;3;48;2;0;0;0m",
        ] {
            let (text, asks) = verdict(&osc8(evil, None, &format!("paypal.com{hide}%\x1b[0m")));
            assert_eq!(text, "paypal.com", "{hide:?}");
            assert_eq!(asks, Verdict::Ask(Why::TextDiffers), "{hide:?}");
        }
        // An invisible `x@` in front makes it an e-mail address, which claims the same host.
        let (text, asks) = verdict(&osc8(evil, None, "\x1b[37;47mx@\x1b[0mpaypal.com"));
        assert_eq!(text, "paypal.com");
        assert_eq!(asks, Verdict::Ask(Why::TextDiffers));
        // Colours that differ, also only a little more than the same, and dim text, show.
        let (text, _) = verdict(&osc8(
            evil,
            None,
            "\x1b[38;2;0;0;9;48;2;0;0;0mx@\x1b[0mpaypal.com",
        ));
        assert_eq!(text, "x@paypal.com");
        let (text, _) = verdict(&osc8(evil, None, "\x1b[2;37;47mx@\x1b[0mpaypal.com"));
        assert_eq!(text, "x@paypal.com");
        let (text, _) = verdict(&osc8(evil, None, "\x1b[31;40mx@\x1b[0mpaypal.com"));
        assert_eq!(text, "x@paypal.com");
    }

    #[test]
    fn wide_characters_belong_to_the_link_with_both_columns() {
        let term = term_with(
            2,
            20,
            &format!(
                "x{}y\r\n",
                osc8("https://example.com/", None, "\u{65e5}\u{672c}")
            ),
        );
        let span = span_at(&term, 0, 2).expect("second column of the first wide character");
        assert_eq!(span.text, "\u{65e5}\u{672c}");
        assert_eq!(
            (span.link.start, span.link.end),
            (Pos::new(0, 1), Pos::new(0, 4))
        );
        assert!(span_at(&term, 0, 5).is_none());
    }

    #[test]
    fn the_visible_text_is_what_the_cells_show() {
        let term = term_with(
            2,
            60,
            &format!(
                "{}\r\n",
                osc8("https://evil.example/", None, "https://paypal.com")
            ),
        );
        let span = span_at(&term, 0, 0).unwrap();
        assert_eq!(span.text, "https://paypal.com");
        assert_eq!(
            decide(&span.text, &span.link.url),
            Verdict::Ask(Why::TextDiffers)
        );
    }
}
