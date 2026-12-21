// SPDX-License-Identifier: GPL-3.0-or-later
//! Erkennung von Web-Adressen im Terminaltext und sicheres Öffnen per `xdg-open`.
//!
//! Erkannt und geöffnet werden ausschließlich `http://` und `https://`. Die Prüfung
//! läuft vor dem Start noch einmal, unabhängig von der Erkennung.

use std::ops::Range;
use std::process::{Command, Stdio};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::Term;

use crate::search::{row_cells, RowCell};

/// Längste erkannte bzw. geöffnete Adresse in Zeichen.
const MAX_URL_CHARS: usize = 2048;

/// Eine Adresse in einer Zeile; Spalten einschließlich.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub start: usize,
    pub end: usize,
    pub url: String,
}

/// Länge des Schemas („http://“ bzw. „https://“) an Position `at`, ohne Beachtung der Schreibweise.
fn scheme_len(chars: &[char], at: usize) -> Option<usize> {
    let starts = |prefix: &str| {
        let len = prefix.chars().count();
        chars.len() >= at + len
            && chars[at..at + len].iter().zip(prefix.chars()).all(|(c, p)| c.to_ascii_lowercase() == p)
    };
    if starts("https://") {
        Some(8)
    } else if starts("http://") {
        Some(7)
    } else {
        None
    }
}

/// Zeichen, die eine Adresse beenden.
fn ends_url(c: char) -> bool {
    c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '`' | '\\')
}

/// Unsichtbare Steuerzeichen für die Schreibrichtung usw., die in Adressen nichts verloren haben.
fn is_invisible_format(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// Schneidet Satzzeichen und unausgewogene schließende Klammern am Ende ab.
fn trim_end(chars: &[char], start: usize, mut end: usize) -> usize {
    while end > start {
        let last = chars[end - 1];
        let open = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' => {
                end -= 1;
                continue;
            }
            ')' => '(',
            ']' => '[',
            '}' => '{',
            _ => break,
        };
        let count = |x: char| chars[start..end].iter().filter(|&&c| c == x).count();
        if count(last) > count(open) {
            end -= 1;
        } else {
            break;
        }
    }
    end
}

/// Zeichenbereiche aller Adressen in `chars`.
pub fn find_url_ranges(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let preceded_by_word = i > 0 && chars[i - 1].is_alphanumeric();
        let Some(scheme) = scheme_len(chars, i).filter(|_| !preceded_by_word) else {
            i += 1;
            continue;
        };
        let body = i + scheme;
        let mut end = body;
        while end < chars.len() && end - i < MAX_URL_CHARS && !ends_url(chars[end]) && !is_invisible_format(chars[end]) {
            end += 1;
        }
        let end = trim_end(chars, i, end);
        // Der Rechnername muss mit einem Buchstaben, einer Ziffer oder „[“ (IPv6) beginnen.
        if end > body && (chars[body].is_alphanumeric() || chars[body] == '[') {
            found.push(i..end);
            i = end;
        } else {
            i += scheme;
        }
    }
    found
}

/// Alle Adressen einer Zeile mit ihren Spalten.
pub fn find_links(cells: &[RowCell]) -> Vec<Link> {
    let chars: Vec<char> = cells.iter().map(|cell| cell.c).collect();
    find_url_ranges(&chars)
        .into_iter()
        .map(|range| {
            let (first, last) = (cells[range.start], cells[range.end - 1]);
            Link {
                start: first.col,
                end: last.col + last.width - 1,
                url: chars[range].iter().collect(),
            }
        })
        .collect()
}

/// Die Adresse, die in Zeile `line` (Rasterkoordinate) die Spalte `col` überdeckt.
pub fn link_at<T>(term: &Term<T>, line: i32, col: usize) -> Option<Link> {
    let grid = term.grid();
    if line < grid.topmost_line().0 || line > grid.bottommost_line().0 {
        return None;
    }
    find_links(&row_cells(grid, line)).into_iter().find(|link| (link.start..=link.end).contains(&col))
}

/// Darf diese Adresse geöffnet werden? Nur http/https mit Rechnernamen, ohne
/// Steuer- und Leerzeichen, in begrenzter Länge.
pub fn is_openable(url: &str) -> bool {
    if url.is_empty() || url.chars().count() > MAX_URL_CHARS {
        return false;
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace() || is_invisible_format(c)) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return false;
    }
    rest.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '[')
}

/// Der Befehl zum Öffnen. Die Adresse ist ein einzelnes Argument ohne Shell; weil sie
/// mit „http“ beginnt, kann sie nicht als Option gelesen werden.
fn command(url: &str) -> Command {
    let mut command = Command::new("xdg-open");
    command.arg(url).stdin(Stdio::null()).stdout(Stdio::null());
    command
}

/// Öffnet die Adresse im Standardbrowser; der Prozess läuft abgekoppelt weiter.
pub fn open(url: &str) -> Result<(), String> {
    if !is_openable(url) {
        return Err("Adresse abgelehnt (nur http und https)".to_owned());
    }
    let mut child = command(url).spawn().map_err(|err| format!("xdg-open konnte nicht gestartet werden: {err}"))?;
    // Der Thread sammelt den beendeten Prozess ein (kein Zombie).
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::tests::term_with;

    fn urls(line: &str) -> Vec<String> {
        let chars: Vec<char> = line.chars().collect();
        find_url_ranges(&chars).into_iter().map(|r| chars[r].iter().collect()).collect()
    }

    #[test]
    fn finds_plain_urls() {
        assert_eq!(urls("siehe https://example.org/pfad?a=1&b=2#x ok"), ["https://example.org/pfad?a=1&b=2#x"]);
        assert_eq!(urls("http://localhost:8080/"), ["http://localhost:8080/"]);
        assert_eq!(urls("a http://a.de b https://b.de"), ["http://a.de", "https://b.de"]);
        assert_eq!(urls("HTTPS://Example.ORG"), ["HTTPS://Example.ORG"]);
        assert_eq!(urls("http://[::1]:80/"), ["http://[::1]:80/"]);
    }

    #[test]
    fn trims_trailing_punctuation() {
        assert_eq!(urls("Siehe https://example.org."), ["https://example.org"]);
        assert_eq!(urls("https://example.org, und"), ["https://example.org"]);
        assert_eq!(urls("(https://example.org/a)"), ["https://example.org/a"]);
        assert_eq!(urls("\"https://example.org\""), ["https://example.org"]);
        assert_eq!(urls("'https://example.org';"), ["https://example.org"]);
        assert_eq!(urls("https://example.org/x?!"), ["https://example.org/x"]);
        assert_eq!(urls("<https://example.org>"), ["https://example.org"]);
    }

    #[test]
    fn keeps_balanced_parentheses() {
        assert_eq!(urls("https://de.wikipedia.org/wiki/Rust_(Programmiersprache)"), ["https://de.wikipedia.org/wiki/Rust_(Programmiersprache)"]);
        assert_eq!(urls("(https://de.wikipedia.org/wiki/Rust_(Sprache))."), ["https://de.wikipedia.org/wiki/Rust_(Sprache)"]);
        assert_eq!(urls("https://example.org/a]"), ["https://example.org/a"]);
        assert_eq!(urls("https://example.org/[a]"), ["https://example.org/[a]"]);
    }

    #[test]
    fn ignores_non_http_and_incomplete() {
        assert!(urls("javascript:alert(1)").is_empty());
        assert!(urls("file:///etc/passwd ftp://x.de").is_empty());
        assert!(urls("http:// leer").is_empty());
        assert!(urls("https://.").is_empty());
        assert!(urls("xhttps://example.org").is_empty());
        assert!(urls("http:/example.org").is_empty());
    }

    #[test]
    fn url_length_is_limited() {
        let long = format!("https://example.org/{}", "a".repeat(5000));
        let found = urls(&long);
        assert_eq!(found.len(), 1);
        assert!(found[0].chars().count() <= MAX_URL_CHARS);
        assert!(is_openable(&found[0]));
        assert!(!is_openable(&long));
    }

    #[test]
    fn only_http_and_https_are_openable() {
        assert!(is_openable("http://example.org"));
        assert!(is_openable("https://example.org/a?b=c"));
        assert!(is_openable("HTTPS://example.org"));
        assert!(!is_openable(""));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("JavaScript://example.org/%0aalert(1)"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(!is_openable("ftp://example.org"));
        assert!(!is_openable("data:text/html,x"));
        assert!(!is_openable("example.org"));
        assert!(!is_openable("http://"));
        assert!(!is_openable("https:// example.org"));
        assert!(!is_openable("-oBeispiel"));
        assert!(!is_openable("https://exa mple.org"));
    }

    #[test]
    fn control_characters_are_rejected() {
        assert!(!is_openable("https://example.org/\u{7}"));
        assert!(!is_openable("https://example.org/\n"));
        assert!(!is_openable("https://example.org/\x1b[31m"));
        assert!(!is_openable("https://example.org/\u{0}"));
        assert!(!is_openable("https://example.org/\u{9b}"));
        assert!(!is_openable("https://example.org/\u{202e}evil"));
        assert!(!is_openable("https://example.org/a\tb"));
    }

    #[test]
    fn open_refuses_unsafe_urls_without_starting_anything() {
        assert!(open("javascript:alert(1)").is_err());
        assert!(open("file:///etc/passwd").is_err());
        assert!(open("https://example.org/\n--help").is_err());
    }

    #[test]
    fn url_is_a_single_argument() {
        let url = "https://example.org/a b;rm -rf ~&x=$(id)";
        let command = command(url);
        let args: Vec<_> = command.get_args().collect();
        assert_eq!(args, [std::ffi::OsStr::new(url)]);
        assert_eq!(command.get_program(), "xdg-open");
    }

    #[test]
    fn finds_link_in_terminal_row() {
        let term = term_with(3, 60, "x \u{65e5} https://example.org/a. fertig\r\n");
        // Das breite Zeichen belegt zwei Spalten: x, Leerzeichen, 日 (2), Leerzeichen → Start bei Spalte 5.
        let link = link_at(&term, 0, 5).expect("Adresse an Spalte 5");
        assert_eq!(link.url, "https://example.org/a");
        assert_eq!((link.start, link.end), (5, 25));
        assert!(link_at(&term, 0, 25).is_some());
        assert!(link_at(&term, 0, 26).is_none());
        assert!(link_at(&term, 0, 4).is_none());
        assert!(link_at(&term, 1, 5).is_none());
        assert!(link_at(&term, 99, 5).is_none());
    }
}
