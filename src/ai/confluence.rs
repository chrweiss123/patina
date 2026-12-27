// SPDX-License-Identifier: GPL-3.0-or-later
//! Markdown to the storage format of Confluence (its XHTML), for documentation from command
//! blocks: saved as an `.xhtml` file or uploaded (`confluence_upload.rs`).
//!
//! Pure and small on purpose: the Markdown the AI writes (and the user edits) uses a handful of
//! constructs, and every one of them maps to one element of the storage format:
//!
//! - ATX headings (`#` to `######`), paragraphs (a line break with two trailing spaces or `\`),
//!   thematic breaks (`---`, `***`, `___`), block quotes (`>`);
//! - bullet (`-`, `*`, `+`) and ordered (`1.`, `1)`) lists, nested by indentation;
//! - fenced code blocks (backticks or tildes) as the `code` macro, with its `language` when it
//!   is one the macro knows ([`language`]), the text in CDATA;
//! - GitHub-style pipe tables (the first row as the header);
//! - inline: code spans, `**strong**`/`__strong__`, `*emphasis*`/`_emphasis_`, links
//!   `[text](url)` and autolinks `<url>` (only `http`, `https` and `mailto`; any other address
//!   leaves the text alone), images as a link with their alt text, backslash escapes.
//!
//! Everything else is text: HTML in the Markdown is never passed through but shown as typed,
//! so the output only ever holds the elements above. Every character of the input goes through
//! [`escape`] or into a CDATA section that cannot be closed early, characters XML forbids become
//! U+FFFD, and every element opened is closed, so the result is always well-formed (fuzz target
//! `confluence_storage`, checked with [`check`]). Nesting is cut at [`MAX_DEPTH`] (deeper
//! structure stays text) and the inline scan remembers where a closing mark is missing, so the
//! work stays near linear whatever the input.

use std::fmt::Write as _;

/// The deepest nesting of lists, quotes and inline marks turned into elements.
pub const MAX_DEPTH: usize = 16;

/// The storage format of `markdown`.
pub fn storage(markdown: &str) -> String {
    let text = clean(markdown);
    let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    let mut out = String::with_capacity(text.len() + text.len() / 4 + 64);
    blocks(&lines, 0, false, &mut out);
    out
}

/// Line ends as `\n`; the characters XML 1.0 does not allow as U+FFFD.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .map(|c| match c {
            '\r' => '\n',
            '\t' | '\n' => c,
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => '\u{fffd}',
            c => c,
        })
        .collect()
}

/// Appends `c` escaped for XML text and attribute values.
fn escape_char(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        c => out.push(c),
    }
}

/// `text` escaped for XML text and attribute values.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    text.chars().for_each(|c| escape_char(c, &mut out));
    out
}

/// `text` as a CDATA section (a `]]>` inside is split over two sections).
fn cdata(text: &str, out: &mut String) {
    out.push_str("<![CDATA[");
    out.push_str(&text.replace("]]>", "]]]]><![CDATA[>"));
    out.push_str("]]>");
}

/// The value of the code macro's `language` for the info string of a fence, if the macro knows
/// it (the names of Confluence Cloud and Data Center; an unknown one would show an error there,
/// so it is left out and the block shows as plain text).
pub fn language(info: &str) -> Option<&'static str> {
    let word = info.split_whitespace().next()?.to_ascii_lowercase();
    Some(match word.as_str() {
        "bash" | "sh" | "shell" | "zsh" | "console" | "shell-session" | "terminal" => "bash",
        "c" | "cpp" | "c++" | "h" | "hpp" => "cpp",
        "cs" | "csharp" | "c#" => "c#",
        "css" => "css",
        "diff" | "patch" => "diff",
        "erlang" | "erl" => "erl",
        "groovy" => "groovy",
        "java" => "java",
        "js" | "javascript" | "json" | "jsonc" => "js",
        "perl" | "pl" => "perl",
        "php" => "php",
        "powershell" | "ps1" | "pwsh" | "ps" => "powershell",
        "python" | "py" | "python3" => "py",
        "ruby" | "rb" => "ruby",
        "scala" => "scala",
        "sql" => "sql",
        "text" | "txt" | "plain" | "plaintext" => "text",
        "vb" | "vbnet" => "vb",
        "xml" | "html" | "xhtml" | "svg" => "xml",
        "yaml" | "yml" => "yml",
        _ => return None,
    })
}

/// The column of the first character after the leading white space (a tab to the next
/// multiple of 4).
fn indent_of(line: &str) -> usize {
    let mut col = 0;
    for c in line.chars() {
        match c {
            ' ' => col += 1,
            '\t' => col += 4 - col % 4,
            _ => break,
        }
    }
    col
}

/// `line` with up to `cols` columns of leading white space taken off (a tab that reaches past
/// them leaves spaces).
fn strip_cols(line: &str, cols: usize) -> String {
    let mut col = 0;
    for (index, c) in line.char_indices() {
        if col >= cols {
            return line[index..].to_owned();
        }
        match c {
            ' ' => col += 1,
            '\t' => {
                let next = col + 4 - col % 4;
                if next > cols {
                    return " ".repeat(next - cols) + &line[index + 1..];
                }
                col = next;
            }
            _ => return line[index..].to_owned(),
        }
    }
    String::new()
}

fn blank(line: &str) -> bool {
    line.trim().is_empty()
}

/// A fence opening on `line`: its character, length, indentation and info string.
fn fence_open(line: &str) -> Option<(char, usize, usize, &str)> {
    let indent = indent_of(line);
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start();
    let c = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|&x| x == c).count();
    let info = rest[len..].trim();
    (len >= 3 && !(c == '`' && info.contains('`'))).then_some((c, len, indent, info))
}

fn fence_close(line: &str, c: char, len: usize) -> bool {
    let rest = line.trim_start();
    indent_of(line) <= 3
        && rest.chars().take_while(|&x| x == c).count() >= len
        && rest.trim_start_matches(c).trim().is_empty()
}

/// An ATX heading on `line`: its level and text.
fn heading(line: &str) -> Option<(usize, &str)> {
    if indent_of(line) > 3 {
        return None;
    }
    let rest = line.trim_start();
    let level = rest.chars().take_while(|&c| c == '#').count();
    let after = &rest[level..];
    if !(1..=6).contains(&level) || !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let text = after.trim();
    // A closing run of `#` after a space is not part of the text.
    let without = text.trim_end_matches('#');
    let text = if without.is_empty() {
        ""
    } else if without.ends_with([' ', '\t']) {
        without.trim_end()
    } else {
        text
    };
    Some((level, text))
}

fn thematic_break(line: &str) -> bool {
    if indent_of(line) > 3 {
        return false;
    }
    let rest: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(c) = rest.chars().next() else {
        return false;
    };
    matches!(c, '-' | '*' | '_') && rest.len() >= 3 && rest.chars().all(|x| x == c)
}

/// The kind of a list's marker: a bullet character, or the delimiter after an ordered number.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Bullet(char),
    Ordered(char),
}

/// A list marker on `line`: its kind, its indentation and the column its content starts at.
fn list_marker(line: &str) -> Option<(Marker, usize, usize)> {
    list_item(line).map(|(marker, indent, content, _)| (marker, indent, content))
}

/// [`list_marker`] and the text of the item on its first line.
fn list_item(line: &str) -> Option<(Marker, usize, usize, String)> {
    let indent = indent_of(line);
    let rest = line.trim_start();
    let (marker, len) = match rest.chars().next()? {
        c @ ('-' | '*' | '+') => (Marker::Bullet(c), 1),
        _ => {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            let delim = rest[digits..].chars().next()?;
            if !(1..=9).contains(&digits) || !matches!(delim, '.' | ')') {
                return None;
            }
            (Marker::Ordered(delim), digits + 1)
        }
    };
    let after = &rest[len..];
    if !(after.is_empty() || after.starts_with([' ', '\t'])) {
        return None;
    }
    let spaces = indent_of(after);
    let gap = if after.trim().is_empty() || spaces > 4 {
        1
    } else {
        spaces
    };
    let first = if after.trim().is_empty() {
        String::new()
    } else {
        strip_cols(after, gap)
    };
    Some((marker, indent, indent + len + gap, first))
}

/// The cells of a table row (outer pipes dropped, `\|` a pipe in the cell).
fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = vec![String::new()];
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'|') => {
                chars.next();
                cells.last_mut().expect("one cell").push('|');
            }
            '|' => cells.push(String::new()),
            c => cells.last_mut().expect("one cell").push(c),
        }
    }
    if line.ends_with('|') && !line.ends_with("\\|") {
        cells.pop();
    }
    cells.iter().map(|cell| cell.trim().to_owned()).collect()
}

/// The number of columns, if `line` is the delimiter row under a header row.
fn delimiter_row(line: &str) -> Option<usize> {
    let row = cells(line);
    let ok = !row.is_empty()
        && row.iter().all(|cell| {
            let inner = cell.strip_prefix(':').unwrap_or(cell);
            let inner = inner.strip_suffix(':').unwrap_or(inner);
            !inner.is_empty() && inner.chars().all(|c| c == '-')
        });
    ok.then_some(row.len())
}

/// Whether a table starts at line `index`: a row with pipes over a delimiter row with as many
/// cells.
fn table_start(lines: &[String], index: usize) -> bool {
    let (Some(head), Some(next)) = (lines.get(index), lines.get(index + 1)) else {
        return false;
    };
    head.contains('|')
        && indent_of(head) <= 3
        && delimiter_row(next).is_some_and(|count| count == cells(head).len())
}

/// Whether `line` starts a list that may end a paragraph: a bullet, or an ordered list from 1
/// (so a line like "2023. was a good year" stays text).
fn interrupts_with_list(line: &str) -> bool {
    let rest = line.trim_start();
    list_marker(line).is_some_and(|(marker, indent, _)| {
        indent <= 3
            && (matches!(marker, Marker::Bullet(_))
                || rest.starts_with("1.")
                || rest.starts_with("1)"))
    })
}

/// Whether line `index` starts a block other than a paragraph (it ends one).
fn starts_block(lines: &[String], index: usize, depth: usize) -> bool {
    let line = &lines[index];
    fence_open(line).is_some()
        || heading(line).is_some()
        || thematic_break(line)
        || (depth < MAX_DEPTH
            && ((indent_of(line) <= 3 && line.trim_start().starts_with('>'))
                || interrupts_with_list(line)))
        || table_start(lines, index)
}

/// The blocks of `lines`; `bare`: paragraphs without `<p>` (a tight list item).
fn blocks(lines: &[String], depth: usize, bare: bool, out: &mut String) {
    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];
        if blank(line) {
            i += 1;
        } else if let Some((c, len, indent, info)) = fence_open(line) {
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !fence_close(&lines[i], c, len) {
                code.push(strip_cols(&lines[i], indent));
                i += 1;
            }
            i += 1;
            out.push_str("<ac:structured-macro ac:name=\"code\">");
            if let Some(language) = language(info) {
                let _ = write!(
                    out,
                    "<ac:parameter ac:name=\"language\">{language}</ac:parameter>"
                );
            }
            out.push_str("<ac:plain-text-body>");
            cdata(&code.join("\n"), out);
            out.push_str("</ac:plain-text-body></ac:structured-macro>\n");
        } else if let Some((level, text)) = heading(line) {
            let _ = write!(out, "<h{level}>");
            inline(text, depth, out);
            let _ = writeln!(out, "</h{level}>");
            i += 1;
        } else if thematic_break(line) {
            out.push_str("<hr/>\n");
            i += 1;
        } else if depth < MAX_DEPTH && indent_of(line) <= 3 && line.trim_start().starts_with('>') {
            let mut quoted = Vec::new();
            while i < lines.len() && indent_of(&lines[i]) <= 3 {
                let Some(rest) = lines[i].trim_start().strip_prefix('>') else {
                    break;
                };
                quoted.push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
                i += 1;
            }
            out.push_str("<blockquote>");
            blocks(&quoted, depth + 1, false, out);
            out.push_str("</blockquote>\n");
        } else if table_start(lines, i) {
            i = table(lines, i, depth, out);
        } else if depth < MAX_DEPTH && list_marker(line).is_some_and(|(_, indent, _)| indent <= 3) {
            i = list(lines, i, depth, out);
        } else {
            let mut text = String::new();
            loop {
                let line = lines[i].trim_start();
                i += 1;
                let last = i >= lines.len() || blank(&lines[i]) || starts_block(lines, i, depth);
                text.push_str(line.trim_end());
                if last {
                    break;
                }
                // Two trailing spaces break the line, like a trailing backslash.
                if line.ends_with("  ") && !line.trim_end().ends_with('\\') {
                    text.push('\\');
                }
                text.push('\n');
            }
            if bare {
                inline(&text, depth, out);
            } else {
                out.push_str("<p>");
                inline(&text, depth, out);
                out.push_str("</p>\n");
            }
        }
    }
}

/// The table starting at `start`; returns the line after it.
fn table(lines: &[String], start: usize, depth: usize, out: &mut String) -> usize {
    let columns = cells(&lines[start]).len();
    let row = |cells: Vec<String>, tag: &str, out: &mut String| {
        out.push_str("<tr>");
        // Cut at the header's width but never filled up: a wide header over many short rows
        // would make the output grow with their product.
        for cell in cells.iter().take(columns) {
            let _ = write!(out, "<{tag}>");
            inline(cell, depth, out);
            let _ = write!(out, "</{tag}>");
        }
        out.push_str("</tr>");
    };
    out.push_str("<table><tbody>");
    row(cells(&lines[start]), "th", out);
    let mut i = start + 2;
    while i < lines.len() && !blank(&lines[i]) && lines[i].contains('|') {
        row(cells(&lines[i]), "td", out);
        i += 1;
    }
    out.push_str("</tbody></table>\n");
    i
}

/// The list starting at `start`; returns the line after it.
fn list(lines: &[String], start: usize, depth: usize, out: &mut String) -> usize {
    let Some((kind, _, _)) = list_marker(&lines[start]) else {
        return start + 1;
    };
    let mut items: Vec<Vec<String>> = Vec::new();
    let mut loose = false;
    let mut i = start;
    while i < lines.len() {
        let Some((_, _, content, first)) = list_item(&lines[i])
            .filter(|(m, indent, _, _)| *m == kind && *indent <= 3 && !thematic_break(&lines[i]))
        else {
            break;
        };
        let mut item = vec![first];
        i += 1;
        let mut gap = false;
        while i < lines.len() {
            let line = &lines[i];
            if blank(line) {
                gap = true;
                item.push(String::new());
            } else if indent_of(line) >= content {
                if gap {
                    loose = true;
                }
                gap = false;
                item.push(strip_cols(line, content));
            } else if list_marker(line).is_some() {
                // The next item, or a list of another kind.
                break;
            } else if !gap && !starts_block(lines, i, depth) {
                // A lazy continuation of the item's paragraph.
                item.push(line.trim_start().to_owned());
            } else {
                break;
            }
            i += 1;
        }
        while item.last().is_some_and(|line| blank(line)) {
            item.pop();
        }
        items.push(item);
        if gap {
            // A blank line between two items makes the list loose; after the last it ends.
            if i < lines.len() && list_marker(&lines[i]).is_some_and(|(m, _, _)| m == kind) {
                loose = true;
            }
        }
    }
    let tag = match kind {
        Marker::Bullet(_) => "ul",
        Marker::Ordered(_) => "ol",
    };
    let _ = write!(out, "<{tag}>");
    for item in &items {
        out.push_str("<li>");
        blocks(item, depth + 1, !loose, out);
        out.push_str("</li>");
    }
    let _ = writeln!(out, "</{tag}>");
    i.max(start + 1)
}

/// The closing marks the inline scan found missing: from the position noted on, a later
/// opening mark of the same kind will not find one either.
#[derive(Default)]
struct Missing {
    /// Per emphasis kind (`*`, `**`, `_`, `__`): the position a search failed from.
    emphasis: [Option<usize>; 4],
    /// The end of a bracket search that found no link: an opening bracket before it fails too.
    bracket: Option<usize>,
    /// Where the address of a destination that made no link ended: an address (not in `<>`)
    /// that starts before it ends there too and fails the same way.
    destination: Option<usize>,
    /// Per length: where the runs of backticks of that length start (made on first use), so a
    /// code span finds its end without scanning the text again for every run.
    code: Option<std::collections::HashMap<usize, Vec<usize>>>,
}

fn emphasis_slot(c: char, len: usize) -> usize {
    usize::from(c == '_') * 2 + (len - 1)
}

/// The inline content `text` as storage format.
fn inline(text: &str, depth: usize, out: &mut String) {
    let chars: Vec<char> = text.chars().collect();
    spans(&chars, depth, false, out);
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
}

/// The length of the run of `c` starting at `at`.
fn run_len(chars: &[char], at: usize, c: char) -> usize {
    chars[at..].iter().take_while(|&&x| x == c).count()
}

/// The position after the code span starting at `at` (a run of backticks), if it closes: at
/// the first whole run of as many backticks after it.
fn code_span_end(chars: &[char], at: usize, missing: &mut Missing) -> Option<(usize, usize)> {
    let len = run_len(chars, at, '`');
    let runs = missing.code.get_or_insert_with(|| {
        let mut runs: std::collections::HashMap<usize, Vec<usize>> = Default::default();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '`' {
                let run = run_len(chars, i, '`');
                runs.entry(run).or_default().push(i);
                i += run;
            } else {
                i += 1;
            }
        }
        runs
    });
    let starts = runs.get(&len)?;
    let close = *starts.get(starts.partition_point(|&start| start <= at))?;
    Some((close, close + len))
}

/// The position after a token the scans step over as one: an escape, a code span or a run of
/// backticks without its end.
fn skip(chars: &[char], at: usize, missing: &mut Missing) -> Option<usize> {
    match chars[at] {
        '\\' if chars.get(at + 1).is_some_and(|&c| is_punct(c)) => Some(at + 2),
        '`' => Some(
            code_span_end(chars, at, missing)
                .map_or(at + run_len(chars, at, '`'), |(_, after)| after),
        ),
        _ => None,
    }
}

/// The start of the closing run for an opening run of `len` marks `c` that ends at `from`.
fn closer(
    chars: &[char],
    from: usize,
    c: char,
    len: usize,
    missing: &mut Missing,
) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if let Some(next) = skip(chars, i, missing) {
            i = next;
            continue;
        }
        if chars[i] != c {
            i += 1;
            continue;
        }
        let run = run_len(chars, i, c);
        let after = chars.get(i + run).copied();
        let before_ok = i > from && !chars[i - 1].is_whitespace();
        let after_ok = c != '_' || !after.is_some_and(char::is_alphanumeric);
        // A single mark closes on a run of one or three and more, a double one on two and more.
        let fits = if len == 1 { run != 2 } else { run >= 2 };
        if before_ok && after_ok && fits {
            // The closing marks are the last of the run, so `***x***` nests.
            return Some(i + run - len);
        }
        i += run;
    }
    None
}

/// A link's destination after `](` at `at`: the address and the position after `)`.
fn destination(chars: &[char], at: usize, missing: &mut Missing) -> Option<(String, usize)> {
    let bare = chars.get(at) != Some(&'<');
    if bare && missing.destination.is_some_and(|end| at <= end) {
        return None;
    }
    let mut i = at;
    let mut url = String::new();
    if !bare {
        i += 1;
        while let Some(&c) = chars.get(i) {
            match c {
                '>' => break,
                '<' | '\n' => return None,
                c => url.push(c),
            }
            i += 1;
        }
        i += 1;
    } else {
        while let Some(&c) = chars.get(i) {
            if c == ')' || c.is_whitespace() {
                break;
            }
            if c == '\\' && chars.get(i + 1).is_some_and(|&n| is_punct(n)) {
                i += 1;
            }
            url.push(chars[i]);
            i += 1;
        }
    }
    let end = i;
    let found = title_and_close(chars, i).map(|after| (url, after));
    if bare && found.is_none() {
        missing.destination = Some(end);
    }
    found
}

/// The position after the `)` that ends a destination, from `at` after its address.
fn title_and_close(chars: &[char], mut i: usize) -> Option<usize> {
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    // An optional title in quotes, ignored; short, so a missing end costs little.
    if let Some(&quote @ ('"' | '\'')) = chars.get(i) {
        let end = chars[i + 1..].iter().take(500).position(|&c| c == quote)?;
        i += end + 2;
        while chars.get(i).is_some_and(|c| c.is_whitespace()) {
            i += 1;
        }
    }
    (chars.get(i) == Some(&')')).then_some(i + 1)
}

/// A link target that may be written as one: an absolute `http`, `https` or `mailto` address
/// without white space, quotes or angle brackets.
pub fn allowed_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let scheme = ["http://", "https://", "mailto:"]
        .iter()
        .find(|scheme| lower.starts_with(*scheme));
    scheme.is_some_and(|scheme| url.len() > scheme.len())
        && url.len() <= 2048
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\''))
}

fn link_open(url: &str, out: &mut String) {
    let _ = write!(out, "<a href=\"{}\">", escape(url));
}

/// Inline content; `in_link`: inside a link's text (no link in it).
fn spans(chars: &[char], depth: usize, in_link: bool, out: &mut String) {
    let deep = depth >= MAX_DEPTH;
    let mut missing = Missing::default();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => match chars.get(i + 1) {
                Some('\n') => {
                    out.push_str("<br/>\n");
                    i += 2;
                }
                Some(&next) if is_punct(next) => {
                    escape_char(next, out);
                    i += 2;
                }
                _ => {
                    out.push('\\');
                    i += 1;
                }
            },
            '`' => match code_span_end(chars, i, &mut missing) {
                Some((close, after)) => {
                    let len = run_len(chars, i, '`');
                    let mut code: String = chars[i + len..close]
                        .iter()
                        .map(|&c| if c == '\n' { ' ' } else { c })
                        .collect();
                    if code.len() >= 2
                        && code.starts_with(' ')
                        && code.ends_with(' ')
                        && !code.trim().is_empty()
                    {
                        code = code[1..code.len() - 1].to_owned();
                    }
                    out.push_str("<code>");
                    out.push_str(&escape(&code));
                    out.push_str("</code>");
                    i = after;
                }
                None => {
                    let len = run_len(chars, i, '`');
                    (0..len).for_each(|_| out.push('`'));
                    i += len;
                }
            },
            '!' if chars.get(i + 1) == Some(&'[') && !in_link && !deep => {
                match link(chars, i + 1, &mut missing) {
                    Some((text, url, after)) => {
                        write_link(&chars[text.0..text.1], &url, depth, out);
                        i = after;
                    }
                    None => {
                        out.push('!');
                        i += 1;
                    }
                }
            }
            '[' if !in_link && !deep => match link(chars, i, &mut missing) {
                Some((text, url, after)) => {
                    write_link(&chars[text.0..text.1], &url, depth, out);
                    i = after;
                }
                None => {
                    out.push('[');
                    i += 1;
                }
            },
            '<' => {
                let end = chars[i + 1..]
                    .iter()
                    .take(2048)
                    .position(|&c| c == '>' || c == '<' || c.is_whitespace());
                let url: Option<String> = end
                    .filter(|&end| chars[i + 1 + end] == '>')
                    .map(|end| chars[i + 1..i + 1 + end].iter().collect());
                match url.filter(|url| !in_link && allowed_url(url)) {
                    Some(url) => {
                        link_open(&url, out);
                        out.push_str(&escape(&url));
                        out.push_str("</a>");
                        i += url.chars().count() + 2;
                    }
                    None => {
                        out.push_str("&lt;");
                        i += 1;
                    }
                }
            }
            '*' | '_' if !deep => {
                let run = run_len(chars, i, c);
                let len = run.min(2);
                let next = chars.get(i + run).copied();
                let prev = i.checked_sub(1).map(|p| chars[p]);
                let opens = next.is_some_and(|n| !n.is_whitespace())
                    && (c == '*' || !prev.is_some_and(char::is_alphanumeric));
                let slot = emphasis_slot(c, len);
                let known_missing = missing.emphasis[slot].is_some_and(|from| from <= i);
                let found = (opens && !known_missing)
                    .then(|| closer(chars, i + len, c, len, &mut missing))
                    .flatten();
                match found {
                    Some(close) => {
                        let tag = if len == 2 { "strong" } else { "em" };
                        let _ = write!(out, "<{tag}>");
                        spans(&chars[i + len..close], depth + 1, in_link, out);
                        let _ = write!(out, "</{tag}>");
                        i = close + len;
                    }
                    None => {
                        if opens && !known_missing {
                            missing.emphasis[slot] = Some(i);
                        }
                        (0..run).for_each(|_| out.push(c));
                        i += run;
                    }
                }
            }
            c => {
                escape_char(c, out);
                i += 1;
            }
        }
    }
}

/// A link whose `[` is at `at`: its text's range, address and the position after it.
fn link(
    chars: &[char],
    at: usize,
    missing: &mut Missing,
) -> Option<((usize, usize), String, usize)> {
    if missing.bracket.is_some_and(|end| at < end) {
        return None;
    }
    let mut i = at + 1;
    let close = loop {
        if i >= chars.len() {
            missing.bracket = Some(chars.len());
            return None;
        }
        if let Some(next) = skip(chars, i, missing) {
            i = next;
            continue;
        }
        match chars[i] {
            ']' => break i,
            _ => i += 1,
        }
    };
    let found = (chars.get(close + 1) == Some(&'('))
        .then(|| destination(chars, close + 2, missing))
        .flatten();
    match found {
        Some((url, after)) => Some(((at + 1, close), url, after)),
        None => {
            missing.bracket = Some(close);
            None
        }
    }
}

/// A link with the text `text` to `url`; only the text when the address is not allowed.
fn write_link(text: &[char], url: &str, depth: usize, out: &mut String) {
    if allowed_url(url) {
        link_open(url, out);
        spans(text, depth + 1, true, out);
        out.push_str("</a>");
    } else {
        spans(text, depth + 1, true, out);
    }
}

/// The elements [`storage`] writes, and their attributes.
#[cfg(any(test, fuzzing))]
const ELEMENTS: &[(&str, &[&str])] = &[
    ("p", &[]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("hr", &[]),
    ("br", &[]),
    ("blockquote", &[]),
    ("ul", &[]),
    ("ol", &[]),
    ("li", &[]),
    ("table", &[]),
    ("tbody", &[]),
    ("tr", &[]),
    ("th", &[]),
    ("td", &[]),
    ("code", &[]),
    ("strong", &[]),
    ("em", &[]),
    ("a", &["href"]),
    ("ac:structured-macro", &["ac:name"]),
    ("ac:parameter", &["ac:name"]),
    ("ac:plain-text-body", &[]),
];

/// Checks that `xml` is well-formed storage format of the kind [`storage`] writes: every
/// element one of [`ELEMENTS`] with only its attributes, opened and closed in order; text and
/// attribute values only with the five XML entities, no `<` or `>` of their own and no character
/// XML forbids; CDATA only in the code macro's body; links only to allowed addresses.
#[cfg(any(test, fuzzing))]
pub fn check(xml: &str) -> Result<(), String> {
    let mut stack: Vec<&str> = Vec::new();
    let mut rest = xml;
    let entity_ok = |s: &str| {
        ["&amp;", "&lt;", "&gt;", "&quot;", "&#39;"]
            .iter()
            .any(|e| s.starts_with(e))
    };
    let char_ok = |c: char| {
        (matches!(c, '\t' | '\n') || (c as u32) >= 0x20) && c != '\u{fffe}' && c != '\u{ffff}'
    };
    let text_ok = |text: &str| -> Result<(), String> {
        for (index, c) in text.char_indices() {
            if c == '&' && !entity_ok(&text[index..]) {
                return Err(format!("bare & in {text:?}"));
            }
            if c == '>' || c == '<' || !char_ok(c) {
                return Err(format!("bad character {c:?} in {text:?}"));
            }
        }
        Ok(())
    };
    while !rest.is_empty() {
        let Some(open) = rest.find('<') else {
            return text_ok(rest).and_then(|()| {
                if stack.is_empty() {
                    Ok(())
                } else {
                    Err(format!("not closed: {stack:?}"))
                }
            });
        };
        text_ok(&rest[..open])?;
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<![CDATA[") {
            if stack.last() != Some(&"ac:plain-text-body") {
                return Err("CDATA outside the code body".into());
            }
            let end = after.find("]]>").ok_or("CDATA not closed")?;
            if let Some(c) = after[..end].chars().find(|&c| !char_ok(c)) {
                return Err(format!("bad character {c:?} in CDATA"));
            }
            rest = &after[end + 3..];
            continue;
        }
        let close = rest.find('>').ok_or("tag not closed")?;
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            if stack.pop() != Some(name) {
                return Err(format!("</{name}> closes the wrong element"));
            }
            continue;
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(tag) => (tag, true),
            None => (tag, false),
        };
        let (name, mut attrs) = tag.split_once(' ').unwrap_or((tag, ""));
        let (name, allowed) = ELEMENTS
            .iter()
            .find(|(element, _)| *element == name)
            .ok_or_else(|| format!("element {name:?} is not written"))?;
        while !attrs.is_empty() {
            let (key, value) = attrs.split_once("=\"").ok_or("attribute without value")?;
            let end = value.find('"').ok_or("attribute not closed")?;
            let value_text = &value[..end];
            if !allowed.contains(&key) {
                return Err(format!("attribute {key:?} on {name}"));
            }
            text_ok(value_text)?;
            if key == "href" {
                let raw = value_text
                    .replace("&quot;", "\"")
                    .replace("&#39;", "'")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&amp;", "&");
                if !allowed_url(&raw) {
                    return Err(format!("link to {raw:?}"));
                }
            }
            attrs = value[end + 1..]
                .strip_prefix(' ')
                .unwrap_or(&value[end + 1..]);
        }
        if !empty {
            stack.push(name);
        }
    }
    if stack.is_empty() {
        Ok(())
    } else {
        Err(format!("not closed: {stack:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(markdown: &str) -> String {
        let out = storage(markdown);
        check(&out).unwrap_or_else(|error| panic!("{error}\n{out}"));
        out
    }

    #[test]
    fn headings_paragraphs_and_breaks() {
        assert_eq!(
            s("# Title #\n\nSome text\nmore."),
            "<h1>Title</h1>\n<p>Some text\nmore.</p>\n"
        );
        assert_eq!(
            s("###### Six\n####### seven"),
            "<h6>Six</h6>\n<p>####### seven</p>\n"
        );
        assert_eq!(s("#hashtag"), "<p>#hashtag</p>\n");
        assert_eq!(s("a  \nb\\\nc"), "<p>a<br/>\nb<br/>\nc</p>\n");
        assert_eq!(s("text\n---\n* * *"), "<p>text</p>\n<hr/>\n<hr/>\n");
        assert_eq!(
            s("> quoted\n> # head"),
            "<blockquote><p>quoted</p>\n<h1>head</h1>\n</blockquote>\n"
        );
        assert_eq!(s("a\r\nb\rc"), "<p>a\nb\nc</p>\n");
    }

    #[test]
    fn code_blocks_become_the_code_macro_with_a_known_language() {
        assert_eq!(
            s("```bash\nsudo systemctl restart nginx\n```"),
            "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">bash</ac:parameter>\
             <ac:plain-text-body><![CDATA[sudo systemctl restart nginx]]></ac:plain-text-body>\
             </ac:structured-macro>\n"
        );
        // Unknown languages are left out; the text is CDATA that a `]]>` cannot end early.
        let out = s("~~~ brainfuck\n<b>&</b> ]]> x\n\n~~~\nafter");
        assert!(!out.contains("language"), "{out}");
        assert!(
            out.contains("<![CDATA[<b>&</b> ]]]]><![CDATA[> x\n]]>"),
            "{out}"
        );
        assert!(out.ends_with("<p>after</p>\n"));
        // Not closed: runs to the end. Indented fences lose their indentation, tabs stay.
        assert!(s("  ```py\n  x = 1\n   y\n```").contains("<![CDATA[x = 1\n y]]>"));
        assert!(s("```make\n\tcc -o a a.c\n").contains("<![CDATA[\tcc -o a a.c\n]]>"));
        assert_eq!(language("Shell session"), Some("bash"));
        assert_eq!(language("YAML"), Some("yml"));
        assert_eq!(language(""), None);
    }

    #[test]
    fn lists_nest_and_tight_items_have_no_paragraphs() {
        assert_eq!(
            s("- one\n- two\n  - deep\n    more\n- three"),
            "<ul><li>one</li><li>two<ul><li>deep\nmore</li></ul>\n</li><li>three</li></ul>\n"
        );
        assert_eq!(
            s("1. first\n\n2) other\n3. second"),
            "<ol><li>first</li></ol>\n<ol><li>other</li></ol>\n<ol><li>second</li></ol>\n"
        );
        assert_eq!(
            s("1. a\n\n   ```sh\n   ls\n   ```\n2. b"),
            "<ol><li><p>a</p>\n<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">bash</ac:parameter>\
             <ac:plain-text-body><![CDATA[ls]]></ac:plain-text-body></ac:structured-macro>\n</li>\
             <li><p>b</p>\n</li></ol>\n"
        );
        assert_eq!(
            s("- a\nlazy\n\npara"),
            "<ul><li>a\nlazy</li></ul>\n<p>para</p>\n"
        );
        assert_eq!(s("-not a list\n2023. no"), "<p>-not a list\n2023. no</p>\n");
        assert_eq!(s("text\n- item"), "<p>text</p>\n<ul><li>item</li></ul>\n");
    }

    #[test]
    fn tables_take_the_first_row_as_header() {
        assert_eq!(
            s("| Host | Port |\n|:---|---:|\n| web | 443 |\n| a \\| b | `x\\|y` |\nafter"),
            "<table><tbody><tr><th>Host</th><th>Port</th></tr><tr><td>web</td><td>443</td></tr>\
             <tr><td>a | b</td><td><code>x|y</code></td></tr></tbody></table>\n<p>after</p>\n"
        );
        // Long rows are cut, short ones stay short; a delimiter row of another width is no table.
        assert!(
            s("a|b\n-|-\n1|\n1|2|3").contains("<tr><td>1</td></tr><tr><td>1</td><td>2</td></tr>")
        );
        assert!(!s("a|b\n---\n").contains("<table>"));
    }

    #[test]
    fn inline_marks_links_and_code() {
        assert_eq!(
            s("**bold** and *it* and __b__ _i_ `a<b>` x"),
            "<p><strong>bold</strong> and <em>it</em> and <strong>b</strong> <em>i</em> <code>a&lt;b&gt;</code> x</p>\n"
        );
        assert_eq!(s("***both***"), "<p><strong><em>both</em></strong></p>\n");
        assert_eq!(s("*a **b** c*"), "<p><em>a <strong>b</strong> c</em></p>\n");
        assert_eq!(
            s("snake_case_name and 2 * 3 * 4"),
            "<p>snake_case_name and 2 * 3 * 4</p>\n"
        );
        assert_eq!(s("`` a ` b ``"), "<p><code>a ` b</code></p>\n");
        assert_eq!(
            s("[the *docs*](https://example.org/a?b=1&c=2 \"title\") and <https://x.org/>"),
            "<p><a href=\"https://example.org/a?b=1&amp;c=2\">the <em>docs</em></a> and \
             <a href=\"https://x.org/\">https://x.org/</a></p>\n"
        );
        assert_eq!(
            s("![logo](https://x.org/l.png)"),
            "<p><a href=\"https://x.org/l.png\">logo</a></p>\n"
        );
        assert_eq!(s("\\*not\\* \\` \\\\"), "<p>*not* ` \\</p>\n");
        assert_eq!(s("[a] [b](c d) [e]("), "<p>[a] [b](c d) [e](</p>\n");
    }

    #[test]
    fn html_and_bad_links_stay_text() {
        assert_eq!(
            s("<script>alert('x')</script> & <b>bold</b>"),
            "<p>&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &lt;b&gt;bold&lt;/b&gt;</p>\n"
        );
        assert_eq!(s("[click](javascript:alert(1))"), "<p>click)</p>\n");
        assert_eq!(
            s("[x](relative/path) <javascript:x>"),
            "<p>x &lt;javascript:x&gt;</p>\n"
        );
        assert_eq!(s("[x](https://a.org/\"onmouseover=\")"), "<p>x</p>\n");
        assert_eq!(
            s("a\u{0}b\u{1b}[31m\u{ffff}"),
            "<p>a\u{fffd}b\u{fffd}[31m\u{fffd}</p>\n"
        );
        assert!(!allowed_url("https://") && allowed_url("mailto:ops@example.org"));
    }

    #[test]
    fn deep_and_long_input_stays_well_formed_and_quick() {
        let deep = "> - ".repeat(200) + "x";
        s(&deep);
        let marks = "*".repeat(100) + "x" + &"_".repeat(99) + &"[".repeat(300);
        s(&marks);
        // CPU time of this thread: a busy machine does not slow the conversion itself.
        let start = crate::cpu_time::CpuInstant::now();
        let long = "*a [b ".repeat(20_000) + &"`".repeat(50);
        s(&long);
        let nested = "- ".repeat(5_000) + "x";
        s(&nested);
        // A wide header over many short rows stays small.
        let wide = "a|".repeat(2_000) + "\n" + &"-|".repeat(2_000) + "\n" + &"|\n".repeat(2_000);
        let out = s(&wide);
        assert!(out.starts_with("<table>") && out.len() < 100_000);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn many_code_spans_without_an_end_stay_quick() {
        // Runs of backticks of 1, 2, 3, … : none finds a run of its own length to end it.
        let ticks: String = (1..800).map(|n| "`".repeat(n) + "x").collect();
        let start = crate::cpu_time::CpuInstant::now();
        for text in [
            ticks.clone(),
            format!("*a {ticks} a*"),
            format!("[a {ticks}](https://x.org/)"),
        ] {
            let out = s(&text);
            assert!(!out.contains("<code>"), "{}", &out[..40]);
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn many_links_without_an_end_stay_quick() {
        // Each `[a](` starts an address that runs to the end of the text without a `)`.
        let start = crate::cpu_time::CpuInstant::now();
        let out = s(&"[a](".repeat(30_000));
        assert!(out.starts_with("<p>[a]("), "{}", &out[..40]);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }

    #[test]
    fn the_check_catches_what_is_not_well_formed() {
        assert!(check("<p>a</p>").is_ok());
        assert!(check("<p>a").is_err());
        assert!(check("<p>a</b>").is_err());
        assert!(check("<script></script>").is_err());
        assert!(check("<p>&nbsp;</p>").is_err());
        assert!(check("<p>a > b</p>").is_err());
        assert!(check("<a href=\"javascript:x\">x</a>").is_err());
        assert!(check("<p onclick=\"x\">x</p>").is_err());
        assert!(check("<p><![CDATA[x]]></p>").is_err());
    }
}
