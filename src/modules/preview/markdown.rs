// SPDX-License-Identifier: GPL-3.0-or-later
//! A reader for the part of CommonMark that READMEs and notes use: ATX and setext headings,
//! paragraphs with hard breaks, emphasis (`*` `_`), strong, `~~strike~~`, code spans, fenced
//! code, block quotes, bullet, numbered and task lists (nested), tables, rules, links, images,
//! autolinks, indented code blocks, reference-style links (`[text][label]`, `[label][]`,
//! `[label]` with a definition `[label]: url` on one line) and a few entities.
//!
//! Left out on purpose: footnotes, link titles, definitions over several lines. HTML is never interpreted: tags are dropped, their text stays. Nothing is
//! fetched: an image is a path for the caller to load (see [`Document::image_paths`]) and a
//! link is text until the user clicks it.
//!
//! Work is bounded: containers nest at most [`MAX_NEST`] deep, the whole document holds at most
//! [`MAX_NODES`] blocks and inline parts, a paragraph is looked at up to [`MAX_PARA`] bytes, and
//! searching for the closing part of a link or emphasis is limited, so no input makes the
//! reader slow or its stack deep.

/// Containers (quote in list in quote ...) nest at most this deep; deeper ones are plain text.
pub const MAX_NEST: usize = 8;
/// Most blocks and inline parts of one document; the rest is cut.
pub const MAX_NODES: usize = 100_000;
/// Longest paragraph, in bytes, that gets inline formatting (the rest is plain).
pub const MAX_PARA: usize = 20_000;
/// Longest link text or URL looked for.
const MAX_LINK: usize = 2000;
const MAX_INLINE_DEPTH: usize = 6;
const MAX_TABLE_ROWS: usize = 5000;
const MAX_TABLE_COLS: usize = 32;
/// Most link definitions kept; later ones are ignored.
const MAX_DEFS: usize = 2000;
/// Longest link label.
const MAX_LABEL: usize = 999;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(u8, Vec<Inline>),
    Para(Vec<Inline>),
    Code {
        lang: String,
        lines: Vec<String>,
    },
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Rule,
    Table(Table),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// A task list item: done or not.
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub align: Vec<Align>,
    pub head: Vec<Vec<Inline>>,
    pub rows: Vec<Vec<Vec<Inline>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Code(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Link { text: Vec<Inline>, url: String },
    Image { alt: String, url: String },
    Break,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
    /// A limit cut the document.
    pub cut: bool,
}

struct Ctx {
    nodes: usize,
    cut: bool,
    /// The link definitions by label (see [`label_key`]); the first definition of a label wins.
    defs: std::collections::HashMap<String, String>,
}

impl Ctx {
    fn take(&mut self) -> bool {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            self.cut = true;
            return false;
        }
        true
    }
}

pub fn parse(lines: &[String]) -> Document {
    let mut ctx = Ctx {
        nodes: 0,
        cut: false,
        defs: definitions(lines),
    };
    let blocks = blocks(lines, 0, &mut ctx);
    Document {
        blocks,
        cut: ctx.cut,
    }
}

impl Document {
    /// The paths of the images (not URLs with a scheme, not absolute), in order, no repeats.
    pub fn image_paths(&self) -> Vec<String> {
        fn inl(v: &[Inline], out: &mut Vec<String>) {
            for i in v {
                match i {
                    Inline::Image { url, .. } if local(url) && !out.contains(url) => {
                        out.push(url.clone());
                    }
                    Inline::Emph(x) | Inline::Strong(x) | Inline::Strike(x) => inl(x, out),
                    Inline::Link { text, .. } => inl(text, out),
                    _ => {}
                }
            }
        }
        fn blk(v: &[Block], out: &mut Vec<String>) {
            for b in v {
                match b {
                    Block::Heading(_, x) | Block::Para(x) => inl(x, out),
                    Block::Quote(x) => blk(x, out),
                    Block::List { items, .. } => items.iter().for_each(|i| blk(&i.blocks, out)),
                    Block::Table(t) => t
                        .head
                        .iter()
                        .chain(t.rows.iter().flatten())
                        .for_each(|c| inl(c, out)),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        blk(&self.blocks, &mut out);
        out
    }
}

/// Whether `url` is a relative path (no scheme, not absolute, no `//`, never a `..` part: an
/// image stays in the folder of the document or below it).
pub fn local(url: &str) -> bool {
    !url.is_empty()
        && !url.split(['/', '\\']).any(|part| part == "..")
        && !url.starts_with('/')
        && !url.starts_with('\\')
        && !url.starts_with('~')
        && !url.contains(':')
        && !url.contains('\0')
}

/// The text of inline parts without formatting.
pub fn plain(v: &[Inline]) -> String {
    let mut s = String::new();
    for i in v {
        match i {
            Inline::Text(t) | Inline::Code(t) => s.push_str(t),
            Inline::Emph(x) | Inline::Strong(x) | Inline::Strike(x) => s.push_str(&plain(x)),
            Inline::Link { text, .. } => s.push_str(&plain(text)),
            Inline::Image { alt, .. } => s.push_str(alt),
            Inline::Break => s.push(' '),
        }
    }
    s
}

// ---- blocks ----

/// A label as links match it: lower case, runs of white space as one blank.
fn label_key(label: &str) -> Option<String> {
    let key = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (!key.is_empty() && key.len() <= MAX_LABEL).then_some(key)
}

/// `(label, url)` of a link definition line `[label]: url "title"`.
fn definition(l: &str) -> Option<(String, String)> {
    if indent_of(l) >= 4 {
        return None;
    }
    let t = l.trim_start().strip_prefix('[')?;
    let end = t.find(']')?;
    let label = &t[..end];
    if label.contains(['[', '\\']) || label.starts_with('^') {
        return None;
    }
    let rest = t[end + 1..].strip_prefix(':')?.trim();
    let (url, tail) = match rest.strip_prefix('<') {
        Some(r) => {
            let e = r.find('>')?;
            (&r[..e], r[e + 1..].trim())
        }
        None => rest
            .split_once([' ', '\t'])
            .map_or((rest, ""), |(u, r)| (u, r.trim())),
    };
    // Nothing but a title may follow the address.
    let title = tail.is_empty()
        || (tail.len() >= 2
            && matches!(
                (tail.as_bytes()[0], tail.as_bytes()[tail.len() - 1]),
                (b'"', b'"') | (b'\'', b'\'') | (b'(', b')')
            ));
    if url.is_empty() || url.len() > MAX_LINK || !title {
        return None;
    }
    Some((label_key(label)?, url.to_owned()))
}

/// The link definitions of a document: the lines of the shape `[label]: url` that start a
/// paragraph, outside fenced code.
fn definitions(lines: &[String]) -> std::collections::HashMap<String, String> {
    let mut defs = std::collections::HashMap::new();
    let mut fenced: Option<(char, usize)> = None;
    let mut starts = true;
    for l in lines {
        if let Some((c, n)) = fenced {
            let t = l.trim();
            if t.len() >= n && t.chars().all(|x| x == c) && indent_of(l) < 4 {
                fenced = None;
            }
            continue;
        }
        if let Some((c, n, _)) = fence(l) {
            fenced = Some((c, n));
            starts = true;
            continue;
        }
        if blank(l) {
            starts = true;
            continue;
        }
        match definition(l).filter(|_| starts) {
            Some((label, url)) => {
                if defs.len() < MAX_DEFS {
                    defs.entry(label).or_insert(url);
                }
            }
            None => starts = false,
        }
    }
    defs
}

fn indent_of(l: &str) -> usize {
    l.len() - l.trim_start_matches(' ').len()
}

fn blank(l: &str) -> bool {
    l.trim().is_empty()
}

/// `(fence char, length, info)` of a code fence line.
fn fence(l: &str) -> Option<(char, usize, &str)> {
    if indent_of(l) >= 4 {
        return None;
    }
    let t = l.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    let info = t[n..].trim();
    (n >= 3 && !(c == '`' && info.contains('`'))).then_some((c, n, info))
}

fn heading(l: &str) -> Option<(u8, &str)> {
    if indent_of(l) >= 4 {
        return None;
    }
    let t = l.trim_start();
    let n = t.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&n) || !(t.len() == n || t[n..].starts_with([' ', '\t'])) {
        return None;
    }
    let body = t[n..].trim();
    let stripped = body.trim_end_matches('#');
    let body = if stripped.is_empty() || stripped.ends_with(' ') {
        stripped.trim()
    } else {
        body
    };
    Some((n as u8, body))
}

fn is_rule(l: &str) -> bool {
    if indent_of(l) >= 4 {
        return false;
    }
    let t: String = l.chars().filter(|c| *c != ' ' && *c != '\t').collect();
    t.len() >= 3 && t.starts_with(['-', '*', '_']) && t.chars().all(|c| t.starts_with(c))
}

/// `(indent, ordered number, delimiter, marker width incl. following spaces, rest)` of a list
/// item line.
struct Marker<'a> {
    indent: usize,
    number: Option<u64>,
    kind: char,
    /// Columns before the content.
    content: usize,
    rest: &'a str,
}

fn marker(l: &str) -> Option<Marker<'_>> {
    let indent = indent_of(l);
    if indent >= 4 {
        return None;
    }
    let t = &l[indent..];
    let b = t.as_bytes();
    let (number, kind, w) = if matches!(b.first(), Some(b'-' | b'*' | b'+')) {
        (None, b[0] as char, 1)
    } else {
        let d = b.iter().take_while(|c| c.is_ascii_digit()).count();
        if d == 0 || d > 9 || !matches!(b.get(d), Some(b'.' | b')')) {
            return None;
        }
        (t[..d].parse().ok(), b[d] as char, d + 1)
    };
    match b.get(w) {
        None => Some(Marker {
            indent,
            number,
            kind,
            content: indent + w + 1,
            rest: "",
        }),
        Some(b' ' | b'\t') => {
            let rest = &t[w..];
            let spaces = rest.len() - rest.trim_start_matches([' ', '\t']).len();
            // five or more spaces: the content is indented code, the marker takes one
            let (take, rest) = if spaces > 4 || spaces == rest.len() {
                (1, &rest[1..])
            } else {
                (spaces, &rest[spaces..])
            };
            Some(Marker {
                indent,
                number,
                kind,
                content: indent + w + take,
                rest,
            })
        }
        _ => None,
    }
}

/// Whether a line starts something that ends a paragraph.
fn interrupts(l: &str) -> bool {
    heading(l).is_some()
        || fence(l).is_some()
        || is_rule(l)
        || (indent_of(l) < 4 && l.trim_start().starts_with('>'))
        || marker(l).is_some_and(|m| !m.rest.trim().is_empty() && m.number.is_none_or(|n| n == 1))
}

fn setext(l: &str) -> Option<u8> {
    if indent_of(l) >= 4 {
        return None;
    }
    let t = l.trim();
    if !t.is_empty() && t.chars().all(|c| c == '=') {
        Some(1)
    } else if !t.is_empty() && t.chars().all(|c| c == '-') {
        Some(2)
    } else {
        None
    }
}

fn blocks(lines: &[String], nest: usize, ctx: &mut Ctx) -> Vec<Block> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].as_str();
        if blank(l) {
            i += 1;
            continue;
        }
        if !ctx.take() {
            break;
        }
        if let Some((c, n, info)) = fence(l) {
            let fence_indent = indent_of(l);
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() {
                let t = lines[i].trim();
                if t.len() >= n && t.chars().all(|x| x == c) && indent_of(&lines[i]) < 4 {
                    i += 1;
                    break;
                }
                let strip = indent_of(&lines[i]).min(fence_indent);
                body.push(lines[i][strip..].to_owned());
                i += 1;
                if body.len() >= super::text::MAX_LINES {
                    ctx.cut = true;
                    break;
                }
            }
            let lang = info.split_whitespace().next().unwrap_or("").to_owned();
            out.push(Block::Code { lang, lines: body });
        } else if let Some((level, text)) = heading(l) {
            out.push(Block::Heading(level, inlines(text, ctx)));
            i += 1;
        } else if is_rule(l) {
            out.push(Block::Rule);
            i += 1;
        } else if indent_of(l) < 4 && l.trim_start().starts_with('>') {
            let mut inner = Vec::new();
            while i < lines.len()
                && indent_of(&lines[i]) < 4
                && lines[i].trim_start().starts_with('>')
            {
                let t = lines[i].trim_start()[1..].to_owned();
                inner.push(t.strip_prefix(' ').map_or(t.clone(), str::to_owned));
                i += 1;
            }
            if nest >= MAX_NEST {
                ctx.cut = true;
                out.push(Block::Para(vec![Inline::Text(inner.join(" "))]));
            } else {
                out.push(Block::Quote(blocks(&inner, nest + 1, ctx)));
            }
        } else if marker(l).is_some() {
            i = list(lines, i, nest, ctx, &mut out);
        } else if indent_of(l) >= 4 {
            // Indented code: lines indented by four or more, blank lines between them kept.
            let mut body: Vec<String> = Vec::new();
            while i < lines.len() && (blank(&lines[i]) || indent_of(&lines[i]) >= 4) {
                body.push(lines[i].get(4..).unwrap_or("").to_owned());
                i += 1;
                if body.len() >= super::text::MAX_LINES {
                    ctx.cut = true;
                    break;
                }
            }
            while body.last().is_some_and(|b| b.trim().is_empty()) {
                body.pop();
            }
            out.push(Block::Code {
                lang: String::new(),
                lines: body,
            });
        } else if definition(l).is_some() {
            // A link definition: not shown, its address is what links use.
            i += 1;
        } else if let Some(t) = table(lines, i, ctx) {
            i = t.1;
            out.push(Block::Table(t.0));
        } else {
            // a paragraph
            let mut para = vec![lines[i].trim_start().to_owned()];
            i += 1;
            let mut level = None;
            while i < lines.len() && !blank(&lines[i]) {
                if let Some(lv) = setext(&lines[i]) {
                    level = Some(lv);
                    i += 1;
                    break;
                }
                if interrupts(&lines[i]) {
                    break;
                }
                para.push(lines[i].trim_start().to_owned());
                i += 1;
            }
            let text = para.join("\n");
            match level {
                Some(lv) => out.push(Block::Heading(lv, inlines(&text.replace('\n', " "), ctx))),
                None => {
                    // A paragraph that is only HTML (a comment, a tag) is nothing, not a gap.
                    let inline = inlines(&text, ctx);
                    if !inline.is_empty() {
                        out.push(Block::Para(inline));
                    }
                }
            }
        }
    }
    out
}

/// A list that starts at `lines[start]`; pushes it and returns the next line.
fn list(lines: &[String], start: usize, nest: usize, ctx: &mut Ctx, out: &mut Vec<Block>) -> usize {
    let first = marker(&lines[start]).expect("checked by the caller");
    let (kind, number) = (first.kind, first.number);
    let mut items = Vec::new();
    let mut i = start;
    while i < lines.len() {
        let Some(m) = marker(&lines[i]) else { break };
        if m.kind != kind || m.number.is_some() != number.is_some() || !ctx.take() {
            break;
        }
        let ci = m.content;
        let mut body = vec![m.rest.to_owned()];
        i += 1;
        while i < lines.len() {
            let l = lines[i].as_str();
            if blank(l) {
                let next = lines[i..].iter().position(|x| !blank(x));
                match next {
                    Some(k) if indent_of(&lines[i + k]) >= ci => {
                        body.push(String::new());
                        i += 1;
                    }
                    _ => break,
                }
            } else if indent_of(l) >= ci {
                body.push(l[ci..].to_owned());
                i += 1;
            } else if !blank(body.last().map_or("", String::as_str))
                && !interrupts(l)
                && marker(l).is_none()
            {
                // a lazy continuation of the paragraph
                body.push(l.trim_start().to_owned());
                i += 1;
            } else {
                break;
            }
        }
        let mut checked = None;
        if let Some(rest) = body[0].strip_prefix("[ ] ") {
            checked = Some(false);
            body[0] = rest.to_owned();
        } else if let Some(rest) = body[0]
            .strip_prefix("[x] ")
            .or_else(|| body[0].strip_prefix("[X] "))
        {
            checked = Some(true);
            body[0] = rest.to_owned();
        }
        let blocks = if nest >= MAX_NEST {
            ctx.cut = true;
            vec![Block::Para(vec![Inline::Text(body.join(" "))])]
        } else {
            blocks(&body, nest + 1, ctx)
        };
        items.push(Item { checked, blocks });
        // blank lines between items
        let mut j = i;
        while j < lines.len() && blank(&lines[j]) {
            j += 1;
        }
        if j < lines.len()
            && marker(&lines[j])
                .is_some_and(|n| n.kind == kind && n.number.is_some() == number.is_some())
        {
            i = j;
        } else {
            break;
        }
    }
    out.push(Block::List {
        start: number,
        items,
    });
    i
}

fn cells(l: &str) -> Vec<String> {
    let t = l.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t
        .strip_suffix('|')
        .filter(|_| !t.ends_with("\\|"))
        .unwrap_or(t);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    let mut code = false;
    for c in t.chars() {
        match c {
            '\\' if !esc => {
                esc = true;
                continue;
            }
            '`' => code = !code,
            '|' if !esc && !code => {
                out.push(std::mem::take(&mut cur).trim().to_owned());
                continue;
            }
            _ => {}
        }
        if esc && c != '|' {
            cur.push('\\');
        }
        esc = false;
        cur.push(c);
        if out.len() >= MAX_TABLE_COLS {
            break;
        }
    }
    out.push(cur.trim().to_owned());
    out.truncate(MAX_TABLE_COLS);
    out
}

fn align_row(l: &str) -> Option<Vec<Align>> {
    if !l.contains('-') {
        return None;
    }
    let mut out = Vec::new();
    for c in cells(l) {
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let core = c.trim_matches(':');
        if core.is_empty() || !core.chars().all(|x| x == '-') {
            return None;
        }
        out.push(match (left, right) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
        });
    }
    Some(out)
}

fn table(lines: &[String], i: usize, ctx: &mut Ctx) -> Option<(Table, usize)> {
    if !lines[i].contains('|') || indent_of(&lines[i]) >= 4 {
        return None;
    }
    let align = align_row(lines.get(i + 1)?)?;
    let head = cells(&lines[i]);
    if head.len() != align.len() {
        return None;
    }
    let mut j = i + 2;
    let mut rows = Vec::new();
    while j < lines.len() && !blank(&lines[j]) && lines[j].contains('|') && !interrupts(&lines[j]) {
        if rows.len() >= MAX_TABLE_ROWS || !ctx.take() {
            ctx.cut = true;
            break;
        }
        let mut row = cells(&lines[j]);
        row.resize(head.len(), String::new());
        rows.push(row.iter().map(|c| inlines(c, ctx)).collect());
        j += 1;
    }
    let head = head.iter().map(|c| inlines(c, ctx)).collect();
    Some((Table { align, head, rows }, j))
}

// ---- inline ----

fn inlines(text: &str, ctx: &mut Ctx) -> Vec<Inline> {
    let (formatted, plain_rest) = if text.len() > MAX_PARA {
        ctx.cut = true;
        let mut at = MAX_PARA;
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        text.split_at(at)
    } else {
        (text, "")
    };
    let mut p = Inl {
        s: formatted.as_bytes(),
        text: formatted,
        no_closer: [0; 6],
        ctx,
    };
    let mut v = p.run(0, formatted.len(), 0);
    if !plain_rest.is_empty() {
        v.push(Inline::Text(plain_rest.replace('\n', " ")));
    }
    v
}

struct Inl<'a, 'c> {
    s: &'a [u8],
    text: &'a str,
    /// Per delimiter kind: from this byte on there is no closer (0: unknown).
    no_closer: [usize; 6],
    ctx: &'c mut Ctx,
}

fn punct(b: u8) -> bool {
    b.is_ascii_punctuation()
}

impl Inl<'_, '_> {
    fn run(&mut self, from: usize, to: usize, depth: usize) -> Vec<Inline> {
        let mut out: Vec<Inline> = Vec::new();
        let mut buf = String::new();
        let mut i = from;
        macro_rules! flush {
            () => {
                if !buf.is_empty() {
                    out.push(Inline::Text(std::mem::take(&mut buf)));
                }
            };
        }
        if depth > MAX_INLINE_DEPTH || !self.ctx.take() {
            return vec![Inline::Text(self.text[from..to].replace('\n', " "))];
        }
        while i < to {
            let b = self.s[i];
            match b {
                b'\\' if i + 1 < to && punct(self.s[i + 1]) => {
                    buf.push(self.s[i + 1] as char);
                    i += 2;
                }
                b'\\' if i + 1 < to && self.s[i + 1] == b'\n' => {
                    flush!();
                    out.push(Inline::Break);
                    i += 2;
                }
                b'\n' => {
                    if buf.ends_with("  ") {
                        let t = buf.trim_end().len();
                        buf.truncate(t);
                        flush!();
                        out.push(Inline::Break);
                    } else {
                        buf.push(' ');
                    }
                    i += 1;
                }
                b'`' => {
                    let n = self.s[i..to].iter().take_while(|c| **c == b'`').count();
                    match self.find_run(b'`', n, i + n, to, true) {
                        Some(j) => {
                            flush!();
                            let code = self.text[i + n..j].replace('\n', " ");
                            let code = if code.len() > 2
                                && code.starts_with(' ')
                                && code.ends_with(' ')
                                && !code.trim().is_empty()
                            {
                                code[1..code.len() - 1].to_owned()
                            } else {
                                code
                            };
                            out.push(Inline::Code(code));
                            i = j + n;
                        }
                        None => {
                            buf.push_str(&self.text[i..i + n]);
                            i += n;
                        }
                    }
                }
                b'!' if i + 1 < to && self.s[i + 1] == b'[' => {
                    if let Some((inner, url, end)) = self.link_at(i + 1, to) {
                        flush!();
                        out.push(Inline::Image {
                            alt: plain(&self.run(inner.0, inner.1, depth + 1)),
                            url,
                        });
                        i = end;
                    } else {
                        buf.push('!');
                        i += 1;
                    }
                }
                b'[' => {
                    if let Some((inner, url, end)) = self.link_at(i, to) {
                        flush!();
                        let text = self.run(inner.0, inner.1, depth + 1);
                        out.push(Inline::Link { text, url });
                        i = end;
                    } else {
                        buf.push('[');
                        i += 1;
                    }
                }
                b'<' => {
                    i = self.angle(i, to, &mut buf, &mut out);
                }
                b'*' | b'_' | b'~' => {
                    let n = self.s[i..to].iter().take_while(|c| **c == b).count();
                    let k = if b == b'~' {
                        if n == 2 {
                            2
                        } else {
                            0
                        }
                    } else if n <= 3 {
                        n
                    } else {
                        0
                    };
                    let before = if i > from { self.s[i - 1] } else { b' ' };
                    let after = self
                        .s
                        .get(i + n)
                        .copied()
                        .filter(|_| i + n < to)
                        .unwrap_or(b' ');
                    let opens = k > 0
                        && !after.is_ascii_whitespace()
                        && (b != b'_' || !before.is_ascii_alphanumeric());
                    let closer = if opens {
                        self.closer(b, k, i + n, to, 0)
                    } else {
                        None
                    };
                    if let Some(j) = closer {
                        flush!();
                        let inner = self.run(i + n, j, depth + 1);
                        out.push(match (b, k) {
                            (b'~', _) => Inline::Strike(inner),
                            (_, 1) => Inline::Emph(inner),
                            (_, 2) => Inline::Strong(inner),
                            _ => Inline::Strong(vec![Inline::Emph(inner)]),
                        });
                        i = j + k;
                    } else {
                        buf.push_str(&self.text[i..i + n]);
                        i += n;
                    }
                }
                b'&' => {
                    if let Some((c, len)) = entity(&self.text[i..to]) {
                        buf.push(c);
                        i += len;
                    } else {
                        buf.push('&');
                        i += 1;
                    }
                }
                _ => {
                    // copy a run of ordinary bytes (UTF-8 continuation bytes never match above)
                    let start = i;
                    while i < to
                        && !matches!(
                            self.s[i],
                            b'\\' | b'\n' | b'`' | b'!' | b'[' | b'<' | b'*' | b'_' | b'~' | b'&'
                        )
                    {
                        i += 1;
                    }
                    if i == start {
                        i += 1;
                    }
                    buf.push_str(&self.text[start..i]);
                }
            }
        }
        flush!();
        out
    }

    /// The start of the next run of exactly `n` `c` in `from..to` (code spans: exactly).
    fn find_run(&self, c: u8, n: usize, from: usize, to: usize, exact: bool) -> Option<usize> {
        let mut i = from;
        let mut scanned = 0;
        while i < to {
            if self.s[i] == c {
                let len = self.s[i..to].iter().take_while(|x| **x == c).count();
                if if exact { len == n } else { len >= n } {
                    return Some(i);
                }
                i += len;
            } else {
                i += 1;
            }
            scanned += 1;
            if scanned > 4 * MAX_PARA {
                return None;
            }
        }
        None
    }

    /// The closing run of `k` of the emphasis character `c` after `from`.
    /// A run that opens a pair of its own (`*a **b** c*`) is skipped together with that pair, as
    /// deep as `MAX_INLINE_DEPTH` allows (`nest`).
    fn closer(&mut self, c: u8, k: usize, from: usize, to: usize, nest: usize) -> Option<usize> {
        let slot = match c {
            b'*' => k - 1,
            b'_' => 3 + (k - 1).min(1),
            _ => 5,
        };
        if self.no_closer[slot] != 0 && from >= self.no_closer[slot] {
            return None;
        }
        let mut i = from;
        while i < to {
            match self.s[i] {
                b'\\' => i += 2,
                b'`' => {
                    let n = self.s[i..to].iter().take_while(|x| **x == b'`').count();
                    i = self
                        .find_run(b'`', n, i + n, to, true)
                        .map_or(i + n, |j| j + n);
                }
                x if x == c => {
                    let len = self.s[i..to].iter().take_while(|y| **y == c).count();
                    let prev = self.s[i - 1];
                    let next = self.s.get(i + len).copied().filter(|_| i + len < to);
                    let ok = len >= k
                        && !prev.is_ascii_whitespace()
                        && (c != b'_' || next.is_none_or(|n| !n.is_ascii_alphanumeric()));
                    if ok {
                        // a longer run closes with its first `k` characters
                        return Some(i);
                    }
                    let nested = len.min(3);
                    let opens = next.is_some_and(|n| !n.is_ascii_whitespace())
                        && (c != b'_' || !prev.is_ascii_alphanumeric())
                        && (c != b'~' || len == 2)
                        && nest < MAX_INLINE_DEPTH;
                    match opens
                        .then(|| self.closer(c, nested, i + len, to, nest + 1))
                        .flatten()
                    {
                        Some(j) => i = j + nested,
                        None => i += len,
                    }
                }
                _ => i += 1,
            }
        }
        self.no_closer[slot] = from.max(1);
        None
    }

    /// `[text](url "title")`, `[text][label]`, `[label][]` or `[label]` at `i` (the `[`): the
    /// text range, the URL and the end.
    fn link_at(&self, i: usize, to: usize) -> Option<((usize, usize), String, usize)> {
        let limit = to.min(i + 1 + MAX_LINK);
        let mut depth = 0usize;
        let mut j = i;
        while j < limit {
            match self.s[j] {
                b'\\' => j += 1,
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if j >= limit || self.s[j] != b']' {
            return None;
        }
        if self.s.get(j + 1) != Some(&b'(') || j + 1 >= to {
            return self.reference_at(i, j, to);
        }
        // the destination
        let start = j + 2;
        let limit = to.min(start + MAX_LINK);
        let mut k = start;
        let mut parens = 0usize;
        while k < limit {
            match self.s[k] {
                b'\\' => k += 1,
                b'(' => parens += 1,
                b')' if parens == 0 => break,
                b')' => parens -= 1,
                _ => {}
            }
            k += 1;
        }
        if k >= limit || self.s[k] != b')' {
            return None;
        }
        let dest = self.text[start..k].trim();
        let url = if let Some(r) = dest.strip_prefix('<') {
            r.split('>').next().unwrap_or("")
        } else {
            dest.split([' ', '\n', '\t']).next().unwrap_or("")
        };
        Some(((i + 1, j), url.to_owned(), k + 1))
    }

    /// A reference link whose text is `[i+1, j)`: the label follows in `[...]` (empty: the text is
    /// the label) or there is none (the text is the label). Only a defined label is a link.
    fn reference_at(
        &self,
        i: usize,
        j: usize,
        to: usize,
    ) -> Option<((usize, usize), String, usize)> {
        if self.ctx.defs.is_empty() {
            return None;
        }
        let (label, end) = if self.s.get(j + 1) == Some(&b'[') && j + 1 < to {
            let limit = to.min(j + 2 + MAX_LABEL);
            let close = (j + 2..limit).find(|&k| self.s[k] == b']' || self.s[k] == b'[')?;
            if self.s[close] != b']' {
                return None;
            }
            let given = &self.text[j + 2..close];
            (
                if given.trim().is_empty() {
                    &self.text[i + 1..j]
                } else {
                    given
                },
                close + 1,
            )
        } else {
            (&self.text[i + 1..j], j + 1)
        };
        let url = self.ctx.defs.get(&label_key(label)?)?;
        Some(((i + 1, j), url.clone(), end))
    }

    /// `<` at `i`: an autolink, a comment or tag (dropped) or a literal. Returns the next index.
    fn angle(&self, i: usize, to: usize, buf: &mut String, out: &mut Vec<Inline>) -> usize {
        let rest = &self.text[i..to];
        if rest.starts_with("<!--") {
            return rest.find("-->").map_or_else(
                || {
                    buf.push('<');
                    i + 1
                },
                |e| i + e + 3,
            );
        }
        let Some(end) = rest.find('>').filter(|e| *e <= MAX_LINK) else {
            buf.push('<');
            return i + 1;
        };
        let inner = &rest[1..end];
        let url_like = inner.split_once(':').is_some_and(|(s, r)| {
            (2..=32).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
                && !r.is_empty()
        }) && !inner.contains([' ', '\n', '<']);
        if url_like {
            if !buf.is_empty() {
                out.push(Inline::Text(std::mem::take(buf)));
            }
            out.push(Inline::Link {
                text: vec![Inline::Text(inner.to_owned())],
                url: inner.to_owned(),
            });
            return i + end + 1;
        }
        let tag = inner.strip_prefix('/').unwrap_or(inner);
        if tag.starts_with(|c: char| c.is_ascii_alphabetic()) && !inner.contains('<') {
            return i + end + 1;
        }
        buf.push('<');
        i + 1
    }
}

fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.find(';').filter(|e| *e <= 10)?;
    let name = &s[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "copy" => '©',
        "mdash" => '—',
        "ndash" => '–',
        _ => {
            let n = name.strip_prefix('#')?;
            let code = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code).filter(|c| !crate::cleantext::is_hidden(*c))?
        }
    };
    Some((c, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn md(s: &str) -> Document {
        let lines: Vec<String> = s.lines().map(str::to_owned).collect();
        parse(&lines)
    }
    fn t(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn indented_lines_are_code_unless_they_continue_a_paragraph() {
        let d = md("Intro\n\n    let a = 1;\n\n      indented more\n    let b = 2;\n\nAfter\n");
        assert_eq!(d.blocks.len(), 3, "{:?}", d.blocks);
        assert_eq!(
            d.blocks[1],
            Block::Code {
                lang: String::new(),
                lines: vec![
                    "let a = 1;".into(),
                    String::new(),
                    "  indented more".into(),
                    "let b = 2;".into()
                ]
            }
        );
        // No code block can interrupt a paragraph: it is a continuation line.
        let d = md("text\n    still the paragraph\n");
        assert_eq!(
            d.blocks,
            vec![Block::Para(vec![t("text still the paragraph")])]
        );
        // Inside a list item the indent counts from the item's content.
        let d = md("- item\n\n      code in the item\n");
        let Block::List { items, .. } = &d.blocks[0] else {
            panic!("{:?}", d.blocks)
        };
        assert!(
            matches!(items[0].blocks.last(), Some(Block::Code { .. })),
            "{:?}",
            items[0]
        );
        // A last blank line is not part of the code.
        let d = md("    x\n    \n\n");
        assert_eq!(
            d.blocks,
            vec![Block::Code {
                lang: String::new(),
                lines: vec!["x".into()]
            }]
        );
    }

    #[test]
    fn reference_links_use_their_definition_and_the_definition_is_not_shown() {
        let d = md("See [the docs][d] and [Home] and [d][] and [nope] and [x][nope].\n\n![pic][p]\n\n[D]: https://example.org/docs \"Docs\"\n[home]: <https://example.org/>\n[p]: img/a.png\n[bad]: x y\n");
        assert_eq!(
            d.blocks.len(),
            3,
            "the definitions are no blocks: {:?}",
            d.blocks
        );
        let Block::Para(p) = &d.blocks[0] else {
            panic!()
        };
        let urls: Vec<&str> = p
            .iter()
            .filter_map(|i| match i {
                Inline::Link { url, .. } => Some(url.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            urls,
            [
                "https://example.org/docs",
                "https://example.org/",
                "https://example.org/docs"
            ]
        );
        assert!(
            plain(p).contains("[nope]") && plain(p).contains("[x][nope]"),
            "{}",
            plain(p)
        );
        assert_eq!(d.image_paths(), ["img/a.png"]);
        // A definition inside fenced code is code, and a line inside a paragraph is text.
        let d = md("```\n[a]: http://x\n```\n\n[a]\n\ntext\n[b]: http://y\n\n[b]\n");
        assert!(d.blocks.iter().all(|b| !matches!(b, Block::Para(p) if p.iter().any(|i| matches!(i, Inline::Link { .. })))), "{:?}", d.blocks);
        // Bounded: many definitions and many references stay quick.
        let many: String = (0..5000)
            .map(|n| format!("[l{n}]: http://x/{n}\n"))
            .collect::<String>()
            + &"[l1] ".repeat(3000);
        let started = std::time::Instant::now();
        let d = md(&many);
        assert!(started.elapsed().as_secs() < 5);
        assert!(!d.blocks.is_empty());
    }

    #[test]
    fn a_pair_inside_emphasis_does_not_close_it() {
        let para = |s: &str| match md(s).blocks.remove(0) {
            Block::Para(p) => p,
            other => panic!("{other:?}"),
        };
        let strong = |s: &str| Inline::Strong(vec![t(s)]);
        assert_eq!(
            para("*a **b** c*"),
            vec![Inline::Emph(vec![t("a "), strong("b"), t(" c")])]
        );
        assert_eq!(
            para("_a __b__ c_"),
            vec![Inline::Emph(vec![t("a "), strong("b"), t(" c")])]
        );
        assert_eq!(
            para("*a **b***"),
            vec![Inline::Emph(vec![t("a "), strong("b")])]
        );
        // An opener without its closer stays text; the outer one still closes.
        assert_eq!(para("*a **b c*"), vec![Inline::Emph(vec![t("a **b c")])]);
        // Strike inside emphasis.
        assert_eq!(
            para("*a ~~b~~ c*"),
            vec![Inline::Emph(vec![
                t("a "),
                Inline::Strike(vec![t("b")]),
                t(" c")
            ])]
        );
        // A comment or a tag alone is no paragraph.
        assert_eq!(
            md("<!-- hidden -->\n\nafter\n").blocks,
            vec![Block::Para(vec![t("after")])]
        );
        // Many openers are bounded and stay text.
        let many = "*a ".repeat(5000);
        let _ = md(&many);
    }

    #[test]
    fn headings_paragraphs_and_inline_formatting() {
        let d = md("# Title #\n\nHello *there* **big** ***both*** ~~gone~~ `code` \\* [a link](http://x.y/z \"t\") ![alt](img/a.png) <https://auto.link> &amp; <b>bold</b>\nnext  \nline\n\nSetext\n===\n");
        assert_eq!(d.blocks[0], Block::Heading(1, vec![t("Title")]));
        let Block::Para(p) = &d.blocks[1] else {
            panic!()
        };
        assert_eq!(
            p,
            &vec![
                t("Hello "),
                Inline::Emph(vec![t("there")]),
                t(" "),
                Inline::Strong(vec![t("big")]),
                t(" "),
                Inline::Strong(vec![Inline::Emph(vec![t("both")])]),
                t(" "),
                Inline::Strike(vec![t("gone")]),
                t(" "),
                Inline::Code("code".into()),
                t(" * "),
                Inline::Link {
                    text: vec![t("a link")],
                    url: "http://x.y/z".into()
                },
                t(" "),
                Inline::Image {
                    alt: "alt".into(),
                    url: "img/a.png".into()
                },
                t(" "),
                Inline::Link {
                    text: vec![t("https://auto.link")],
                    url: "https://auto.link".into()
                },
                t(" & bold next"),
                Inline::Break,
                t("line"),
            ]
        );
        assert_eq!(d.blocks[2], Block::Heading(1, vec![t("Setext")]));
        assert_eq!(d.image_paths(), vec!["img/a.png"]);
    }

    #[test]
    fn code_quotes_rules_and_lists_nest() {
        let d = md("```rust\nfn main() {}\n```\n\n> quote\n> more\n>\n> - in\n\n---\n\n1. one\n2. two\n   - sub\n   - [x] done\n\n- a\n\n  para\n- b\nlazy\n");
        assert_eq!(
            d.blocks[0],
            Block::Code {
                lang: "rust".into(),
                lines: vec!["fn main() {}".into()]
            }
        );
        let Block::Quote(q) = &d.blocks[1] else {
            panic!()
        };
        assert_eq!(q.len(), 2);
        assert_eq!(d.blocks[2], Block::Rule);
        let Block::List { start, items } = &d.blocks[3] else {
            panic!()
        };
        assert_eq!((*start, items.len()), (Some(1), 2));
        let Block::List { items: sub, .. } = &items[1].blocks[1] else {
            panic!()
        };
        assert_eq!(sub[1].checked, Some(true));
        let Block::List { start, items } = &d.blocks[4] else {
            panic!()
        };
        assert_eq!((*start, items.len()), (None, 2));
        assert_eq!(items[0].blocks.len(), 2);
        assert_eq!(items[1].blocks, vec![Block::Para(vec![t("b lazy")])]);
    }

    #[test]
    fn tables_have_alignment_and_escaped_bars() {
        let d = md("| a | b \\| c |\n|:-|--:|\n| 1 | `x|y` |\n| 2 |\n\nafter\n");
        let Block::Table(tb) = &d.blocks[0] else {
            panic!()
        };
        assert_eq!(tb.align, vec![Align::Left, Align::Right]);
        assert_eq!(tb.head[1], vec![t("b | c")]);
        assert_eq!(tb.rows.len(), 2);
        assert_eq!(tb.rows[1][1], Vec::<Inline>::new());
        assert_eq!(d.blocks[1], Block::Para(vec![t("after")]));
        // a single line with bars is a paragraph
        assert!(matches!(md("a | b\n").blocks[0], Block::Para(_)));
    }

    #[test]
    fn html_is_dropped_not_interpreted_and_urls_are_only_text() {
        let d = md("<script>alert(1)</script><!-- hid --> <a href=\"javascript:x\">x</a> [c](javascript:alert(1))\n");
        let Block::Para(p) = &d.blocks[0] else {
            panic!()
        };
        assert_eq!(plain(p), "alert(1) x c");
        assert!(d.image_paths().is_empty());
        for url in [
            "https://x/a.png",
            "/etc/passwd",
            "~/a",
            "file:///x",
            "a:b",
            "",
        ] {
            assert!(!local(url), "{url}");
        }
        assert!(local("docs/a.png") && local("./a.png") && local("a..b/c.png"));
        for url in [
            "../a.png",
            "a/../../b.png",
            "a/..",
            "..",
            "a\\..\\b.png",
            "./../a",
        ] {
            assert!(!local(url), "{url}");
        }
    }

    #[test]
    fn hostile_input_stays_bounded() {
        let started = std::time::Instant::now();
        // nesting
        let q = "> ".repeat(5000) + "x\n";
        let d = md(&q);
        assert!(d.cut);
        let l = "- ".repeat(5000) + "x\n";
        assert!(md(&l).cut);
        // unclosed delimiters, brackets, backticks, angle brackets
        for unit in [
            "*a ",
            "_a ",
            "[a ",
            "![",
            "`a ",
            "<a ",
            "**a ",
            "~~a ",
            "[a](b ",
            "&#x41 ",
            "*a **b ",
            "_a __b ",
            "~~a ~~b ",
            "*a _b ~~c ",
            "***a ",
            "*a **b ***c ",
        ] {
            let s = unit.repeat(10_000);
            let _ = md(&s);
        }
        // many blocks
        let many = "# h\n".repeat(200_000);
        let d = md(&many);
        assert!(d.cut && d.blocks.len() <= MAX_NODES);
        // a huge table
        let table = "|a|b|\n|-|-|\n".to_owned() + &"|1|2|\n".repeat(100_000);
        let Block::Table(tb) = &md(&table).blocks[0] else {
            panic!()
        };
        assert!(tb.rows.len() <= MAX_TABLE_ROWS);
        assert!(
            started.elapsed().as_secs() < 20,
            "took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_long_paragraph_is_formatted_only_up_to_the_limit() {
        let text = format!("*{}* {}", "a".repeat(MAX_PARA), "**x**");
        let d = md(&text);
        assert!(d.cut);
        let Block::Para(p) = &d.blocks[0] else {
            panic!()
        };
        assert!(matches!(p.last(), Some(Inline::Text(t)) if t.contains("**x**")));
    }
}
