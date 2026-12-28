// SPDX-License-Identifier: GPL-3.0-or-later
//! Runbooks: Markdown files whose fenced code blocks are steps the user runs one at a time
//! from the sidebar (see `runbooks_app.rs`).
//!
//! This module is pure data and logic: the folder (`runbooks/` next to the config file), the
//! list of files, the Markdown subset that is read, and the command a step becomes with the
//! values of its variables.
//!
//! The Markdown subset: ATX headings (`#` … `######`), fenced code blocks (``` or `~~~`, at
//! least three, indented by at most three spaces; the first word after the fence is the
//! language, shown only), and paragraphs (every other non-blank line, joined). Each code block
//! is one step. Nothing else of Markdown is interpreted; it is shown as text.
//!
//! Trust boundary: a runbook may come from someone else (a wiki, a colleague). The file, the
//! number of steps and the length of a step are bounded; a step that is too long, holds a
//! control or invisible character other than tab and line break, or whose code block is not
//! closed is left out with a problem the sidebar shows (never cut or cleaned: a cut command
//! is another command). Nothing here runs anything: the app asks before every step and sends
//! it the way a paste goes (broadcast, the live host guard).
//!
//! Variables are snippet placeholders (`{{name}}`, see `snippets::segments`). Their values are
//! put in the way the values of rule placeholders are (`rules::template::render`): cleaned and
//! single-quoted as one shell word, refused inside quotes, after a backslash or `$`, where bash
//! evaluates arithmetic, and when they hold a backslash or a single quote or start with a dash.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::i18n::{count_text, fill, tr};
use crate::rules::template::{self, RenderError, Values};
use crate::snippets;

/// Largest runbook file that is read.
pub const MAX_FILE_BYTES: u64 = 256 << 10;
/// Most steps of one runbook; later code blocks are left out.
pub const MAX_STEPS: usize = 200;
/// Longest step, in bytes (the most a pane takes at once from a rule or a plugin).
pub const MAX_STEP_BYTES: usize = crate::plugin::api::MAX_SEND;
/// Most headings and paragraphs of one runbook; later ones are left out.
pub const MAX_TEXTS: usize = 2000;
/// Longest heading or paragraph shown, in characters (longer ones are shortened).
pub const MAX_TEXT_CHARS: usize = 2000;
/// Most runbook files listed.
pub const MAX_FILES: usize = 200;
/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 80;

/// The folder of the runbooks: `runbooks/` next to the config file
/// (`$XDG_CONFIG_HOME/patina/runbooks/`).
pub fn folder_beside(config_file: &Path) -> PathBuf {
    config_file.with_file_name("runbooks")
}

/// A piece of a runbook, in the order of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// A heading of level 1 to 6.
    Heading(u8, String),
    /// A paragraph, its lines joined by spaces.
    Text(String),
    /// The step with this index in `Runbook::steps`.
    Step(usize),
}

/// One step: the text of a code block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    /// The code, lines separated by `\n`, without the line end of the last one.
    pub code: String,
    /// The first word after the opening fence (may be empty); only shown.
    pub lang: String,
    /// The distinct variables (`{{name}}`), in order of appearance.
    pub variables: Vec<String>,
}

/// Why something of a runbook was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Problem {
    /// A code block was not closed.
    Unclosed,
    /// A step was longer than [`MAX_STEP_BYTES`].
    TooLong,
    /// A step held a control or invisible character.
    Hidden,
    /// A step had more variables than a command may have.
    TooManyVariables,
    /// More than [`MAX_STEPS`] steps.
    TooManySteps,
    /// More than [`MAX_TEXTS`] headings and paragraphs.
    TooManyTexts,
}

impl Problem {
    /// The message for `count` left-out pieces of this kind.
    pub fn message(self, count: usize) -> String {
        match self {
            Problem::Unclosed => count_text(
                count,
                "1 code block is not closed and was left out.",
                "{count} code blocks are not closed and were left out.",
            ),
            Problem::TooLong => count_text(
                count,
                "1 step is too long and was left out.",
                "{count} steps are too long and were left out.",
            ),
            Problem::Hidden => count_text(
                count,
                "1 step holds control or invisible characters and was left out.",
                "{count} steps hold control or invisible characters and were left out.",
            ),
            Problem::TooManyVariables => count_text(
                count,
                "1 step has too many variables and was left out.",
                "{count} steps have too many variables and were left out.",
            ),
            Problem::TooManySteps => count_text(
                count,
                "1 step past the limit was left out.",
                "{count} steps past the limit were left out.",
            ),
            Problem::TooManyTexts => count_text(
                count,
                "1 paragraph past the limit was left out.",
                "{count} paragraphs past the limit were left out.",
            ),
        }
    }
}

/// A parsed runbook.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Runbook {
    /// The text of the first level 1 heading, else empty (the app shows the file name then).
    pub title: String,
    pub items: Vec<Item>,
    pub steps: Vec<Step>,
    /// What was left out, with how often (sorted by kind).
    pub problems: BTreeMap<Problem, usize>,
}

impl Runbook {
    /// The problems as lines for the sidebar.
    pub fn problem_lines(&self) -> Vec<String> {
        self.problems
            .iter()
            .map(|(problem, count)| problem.message(*count))
            .collect()
    }

    fn problem(&mut self, problem: Problem) {
        *self.problems.entry(problem).or_default() += 1;
    }

    fn text(&mut self, item: Item) {
        // Every step has one item; the rest are headings and paragraphs.
        if self.items.len() - self.steps.len() >= MAX_TEXTS {
            self.problem(Problem::TooManyTexts);
        } else {
            self.items.push(item);
        }
    }

    fn step(&mut self, code: String, lang: String) {
        if code.trim().is_empty() {
            return;
        }
        let problem = if code.len() > MAX_STEP_BYTES {
            Some(Problem::TooLong)
        } else if code
            .chars()
            .any(|c| c != '\n' && c != '\t' && crate::cleantext::is_hidden(c))
        {
            Some(Problem::Hidden)
        } else if self.steps.len() >= MAX_STEPS {
            Some(Problem::TooManySteps)
        } else {
            None
        };
        if let Some(problem) = problem {
            self.problem(problem);
            return;
        }
        let variables = snippets::placeholders(&code);
        if variables.len() > template::MAX_PLACEHOLDERS {
            self.problem(Problem::TooManyVariables);
            return;
        }
        self.items.push(Item::Step(self.steps.len()));
        self.steps.push(Step {
            code,
            lang,
            variables,
        });
    }
}

/// A heading or paragraph as shown: control and invisible characters removed, shortened.
fn shown_text(raw: &str) -> String {
    crate::cleantext::one_line_max(raw, MAX_TEXT_CHARS)
}

/// The opening fence of a code block: its character, length, indentation and the language.
fn opening_fence(line: &str) -> Option<(char, usize, usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let fence = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let length = rest.len() - rest.trim_start_matches(fence).len();
    if length < 3 {
        return None;
    }
    let info = rest[length..].trim();
    // CommonMark: the info string of a backtick fence holds no backtick.
    if fence == '`' && info.contains('`') {
        return None;
    }
    let lang = info.split_whitespace().next().unwrap_or("");
    Some((fence, length, indent, shown_text(lang)))
}

/// Whether `line` closes a block opened by `length` × `fence`.
fn closes(line: &str, fence: char, length: usize) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let rest = line[indent..].trim_end();
    rest.len() >= length && rest.chars().all(|c| c == fence)
}

/// An ATX heading: its level and text (also for host notes, `host_info.rs`).
pub fn heading(line: &str) -> Option<(u8, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let level = rest.len() - rest.trim_start_matches('#').len();
    if !(1..=6).contains(&level) {
        return None;
    }
    let text = &rest[level..];
    if !text.is_empty() && !text.starts_with([' ', '\t']) {
        return None;
    }
    // A closing sequence of `#` after a blank goes.
    let text = text.trim();
    let text = match text.trim_end_matches('#') {
        stripped if stripped.is_empty() || stripped.ends_with([' ', '\t']) => stripped.trim_end(),
        _ => text,
    };
    Some((level as u8, text))
}

/// Reads a runbook. Never fails: what cannot be used is left out and counted in `problems`.
/// The work is linear in the text; the caller bounds the text ([`MAX_FILE_BYTES`]).
pub fn parse(text: &str) -> Runbook {
    let mut book = Runbook::default();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut lines = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line));
    let flush = |book: &mut Runbook, paragraph: &mut Vec<&str>| {
        if !paragraph.is_empty() {
            let joined = paragraph.join(" ");
            paragraph.clear();
            book.text(Item::Text(shown_text(&joined)));
        }
    };
    while let Some(line) = lines.next() {
        if let Some((fence, length, indent, lang)) = opening_fence(line) {
            flush(&mut book, &mut paragraph);
            let mut code = String::new();
            let mut closed = false;
            for line in lines.by_ref() {
                if closes(line, fence, length) {
                    closed = true;
                    break;
                }
                // Up to the fence's indentation is taken off each line (CommonMark); past the
                // limit the text is not kept (the step is left out anyway).
                if code.len() <= MAX_STEP_BYTES {
                    let strip = line.len() - line.trim_start_matches(' ').len();
                    code.push_str(&line[strip.min(indent)..]);
                    code.push('\n');
                }
            }
            if !closed {
                book.problem(Problem::Unclosed);
                break;
            }
            code.pop();
            book.step(code, lang);
        } else if let Some((level, text)) = heading(line) {
            flush(&mut book, &mut paragraph);
            let text = shown_text(text);
            if level == 1 && book.title.is_empty() {
                book.title = crate::cleantext::one_line_max(&text, MAX_TITLE_CHARS);
            }
            book.text(Item::Heading(level, text));
        } else if line.trim().is_empty() {
            flush(&mut book, &mut paragraph);
        } else if paragraph.len() < 1000 {
            paragraph.push(line.trim());
        }
    }
    flush(&mut book, &mut paragraph);
    book
}

/// The command step `step` becomes with `values` (by variable name). Without variables it is
/// the code as written. With variables each line is rendered the way a rule's command is
/// (`rules::template::render`): every value single-quoted as one word, refused where quoting
/// does not protect it. A line therefore has to close its own quotes. A variable in the text of
/// a here-document (`<<EOF`) is refused: the shell expands `$(…)` there, quotes or not.
pub fn command(step: &Step, values: &BTreeMap<String, String>) -> Result<String, RenderError> {
    if step.variables.is_empty() {
        return Ok(step.code.clone());
    }
    let values = Values(values.clone());
    let mut lines = Vec::new();
    // The delimiters of the here-documents whose text comes next (and whether tabs go first).
    let mut bodies: std::collections::VecDeque<(String, bool)> = Default::default();
    for line in step.code.split('\n') {
        if let Some((end, tabs)) = bodies.front() {
            let text = if *tabs {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if text == end {
                bodies.pop_front();
            } else if !snippets::placeholders(line).is_empty() {
                return Err(RenderError::Quoted);
            }
            lines.push(line.to_owned());
            continue;
        }
        lines.push(template::render(line, &values)?.command);
        bodies.extend(here_documents(line));
    }
    Ok(lines.join("\n"))
}

/// The here-documents a line opens (`<<EOF`, `<<-'EOF'`), in order: their delimiter without
/// quotes, and whether leading tabs are taken off their lines (`<<-`). Quotes in the line are
/// not followed: a `<<` inside them counts too (a variable after it is then refused).
fn here_documents(line: &str) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find("<<") {
        rest = &rest[at + 2..];
        if let Some(after) = rest.strip_prefix('<') {
            // A here-string (`<<<`).
            rest = after.trim_start_matches('<');
            continue;
        }
        // Only one `-` belongs to the operator: in `<<--EOF` the delimiter is `-EOF`.
        let (tabs, word) = match rest.strip_prefix('-') {
            Some(word) => (true, word),
            None => (false, rest),
        };
        let word = word.trim_start_matches([' ', '\t']);
        let end = word
            .find(|c: char| c.is_whitespace() || ";|&<>()".contains(c))
            .unwrap_or(word.len());
        let delimiter: String = word[..end]
            .chars()
            .filter(|c| !matches!(c, '\'' | '"' | '\\'))
            .collect();
        found.push((delimiter, tabs));
        rest = &word[end..];
    }
    found
}

/// Why [`command`] failed, in words.
pub fn render_error_text(error: &RenderError) -> &'static str {
    match error {
        RenderError::Value => tr(
            "A value holds a backslash, a single quote, a backtick, $( or ${, or starts with a dash: it cannot be put in safely.",
        ),
        RenderError::Quoted => {
            tr("A variable stands inside quotes, after a backslash, after a $ or in the text of a here-document: Patina quotes its value itself.")
        }
        RenderError::Unclosed => {
            tr("A line with a variable does not close its quotes; such a step cannot take values.")
        }
        RenderError::TooLong => tr("The command is too long."),
        RenderError::Control | RenderError::Unknown => tr("The command cannot be built from these values."),
    }
}

/// One runbook file in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The file name without `.md`, shown in the list.
    pub name: String,
    pub path: PathBuf,
}

/// The runbook files in `folder`: regular files (or links to them) ending in `.md` or
/// `.markdown`, sorted by name, at most [`MAX_FILES`]. The flag says whether more were
/// there. A missing folder is an empty list.
pub fn list(folder: &Path) -> std::io::Result<(Vec<Entry>, bool)> {
    let read = match std::fs::read_dir(folder) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), false)),
        other => other?,
    };
    let mut entries = Vec::new();
    let mut more = false;
    // The folder is the user's, but it can be large: only so many names are looked at.
    for found in read.flatten().take(MAX_FILES * 20) {
        let path = found.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(stem) = name
            .strip_suffix(".md")
            .or_else(|| name.strip_suffix(".markdown"))
        else {
            continue;
        };
        if stem.is_empty() || name.starts_with('.') || !path.is_file() {
            continue;
        }
        if entries.len() == MAX_FILES {
            more = true;
            break;
        }
        entries.push(Entry {
            name: crate::cleantext::one_line_max(stem, MAX_TITLE_CHARS),
            path,
        });
    }
    entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok((entries, more))
}

/// Reads and parses the runbook at `path` (a regular UTF-8 file of at most
/// [`MAX_FILE_BYTES`]); the error is a sentence for the sidebar.
pub fn load(path: &Path) -> Result<Runbook, String> {
    match crate::config::read_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(text)) => Ok(parse(&text)),
        Ok(None) => Err(tr("The runbook file is gone.").to_owned()),
        Err(err) => Err(fill(
            tr("The runbook could not be read: {error}"),
            &[("error", &err.to_string())],
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(book: &Runbook) -> Vec<&str> {
        book.steps.iter().map(|step| step.code.as_str()).collect()
    }

    #[test]
    fn headings_text_and_code_blocks_become_items_and_steps() {
        let book = parse(
            "# Restart web\r\n\nFirst check the\nservice.\n\n```sh\nsystemctl status web\n```\n\
             ## Then\n~~~\nsudo systemctl restart web\nsystemctl is-active web\n~~~\n",
        );
        assert_eq!(book.title, "Restart web");
        assert_eq!(
            book.items,
            [
                Item::Heading(1, "Restart web".into()),
                Item::Text("First check the service.".into()),
                Item::Step(0),
                Item::Heading(2, "Then".into()),
                Item::Step(1),
            ]
        );
        assert_eq!(
            steps(&book),
            [
                "systemctl status web",
                "sudo systemctl restart web\nsystemctl is-active web"
            ]
        );
        assert_eq!(book.steps[0].lang, "sh");
        assert!(book.problems.is_empty());
    }

    #[test]
    fn fences_follow_commonmark_closely_enough() {
        // A longer closing fence closes; a shorter or other one does not; indentation of the
        // fence is taken off the lines.
        let book = parse("  ````\n  a ```\n    b\n ~~~~\n```\n``````\n# not a heading\n");
        assert_eq!(steps(&book), ["a ```\n  b\n~~~~\n```"]);
        // Four spaces are no fence; a backtick in the info string is none either.
        let book = parse("    ```\n    x\n    ```\n``` a`b\ny\n");
        assert!(book.steps.is_empty(), "{book:?}");
        // An empty block is no step.
        assert!(parse("```\n\n  \n```\n").steps.is_empty());
        // Headings need a blank after the hashes; closing hashes go.
        let book = parse("#no\n####### seven\n### Three ###\n#\n");
        assert_eq!(
            book.items,
            [
                Item::Text("#no ####### seven".into()),
                Item::Heading(3, "Three".into()),
                Item::Heading(1, String::new()),
            ]
        );
    }

    #[test]
    fn what_cannot_be_used_is_left_out_with_a_problem() {
        let long = "x".repeat(MAX_STEP_BYTES + 1);
        let fit = "y".repeat(MAX_STEP_BYTES);
        let many: String = (0..13).map(|i| format!("{{{{v{i}}}}} ")).collect();
        let text = format!(
            "```\n{long}\n```\n```\n{fit}\n```\n```\necho a\u{1b}[2J\n```\n```\nls\u{202e}x\n```\n\
             ```\n{many}\n```\n```\nunclosed\n"
        );
        let book = parse(&text);
        assert_eq!(steps(&book), [fit.as_str()]);
        assert_eq!(
            book.problems,
            BTreeMap::from([
                (Problem::Unclosed, 1),
                (Problem::TooLong, 1),
                (Problem::Hidden, 2),
                (Problem::TooManyVariables, 1),
            ])
        );
        assert_eq!(book.problem_lines().len(), 4);
        // Tabs stay.
        assert_eq!(steps(&parse("```\na\tb\n```")), ["a\tb"]);
    }

    #[test]
    fn steps_and_texts_are_bounded() {
        let text = "```\nls\n```\npara\n\n".repeat(MAX_STEPS + 5);
        let book = parse(&text);
        assert_eq!(book.steps.len(), MAX_STEPS);
        assert_eq!(book.problems.get(&Problem::TooManySteps), Some(&5));
        let text = "p\n\n".repeat(MAX_TEXTS + 3);
        let book = parse(&text);
        assert_eq!(book.items.len(), MAX_TEXTS);
        assert_eq!(book.problems.get(&Problem::TooManyTexts), Some(&3));
        let long = "w ".repeat(MAX_TEXT_CHARS);
        let book = parse(&long);
        let Item::Text(shown) = &book.items[0] else {
            panic!("{book:?}");
        };
        // Shortened with an ellipsis after the limit.
        assert!(shown.chars().count() <= MAX_TEXT_CHARS + 1);
        let title = parse(&format!("# {}", "t".repeat(500))).title;
        assert!(title.chars().count() <= MAX_TITLE_CHARS + 1);
        // The largest file of nothing but paragraphs is read in linear time (CPU time, loose).
        let started = crate::cpu_time::CpuInstant::now();
        let book = parse(&"p\n\n".repeat(MAX_FILE_BYTES as usize / 3));
        assert_eq!(book.items.len(), MAX_TEXTS);
        assert!(
            started.elapsed().as_millis() < 500,
            "{:?}",
            started.elapsed()
        );
    }

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn variables_are_quoted_like_rule_placeholders() {
        let book = parse("```\nssh {{host}} uptime\necho {{ host }} {{n}}\n```");
        let step = &book.steps[0];
        assert_eq!(step.variables, ["host", "n"]);
        assert_eq!(
            command(step, &values(&[("host", "web 1;reboot"), ("n", "")])),
            Ok("ssh 'web 1;reboot' uptime\necho 'web 1;reboot' ''".into())
        );
        // Line breaks and control characters in a value are removed.
        assert_eq!(
            command(step, &values(&[("host", "a\nb\u{1b}"), ("n", "1")])),
            Ok("ssh 'ab' uptime\necho 'ab' '1'".into())
        );
        // A value the quoting cannot carry safely builds no command.
        for bad in ["it's", "a\\b", "-oProxyCommand=x"] {
            assert_eq!(
                command(step, &values(&[("host", bad), ("n", "1")])),
                Err(RenderError::Value),
                "{bad}"
            );
        }
        // A placeholder split over two lines is text: the step has no variable and is sent as
        // written (each line is filled in on its own).
        let split = parse("```\nrestart {{ service \n}} now\n```");
        assert!(split.steps[0].variables.is_empty());
        assert_eq!(
            command(&split.steps[0], &values(&[("service", "x")])),
            Ok("restart {{ service \n}} now".into())
        );
        // Without a value: no command either.
        assert_eq!(
            command(step, &values(&[("host", "x")])),
            Err(RenderError::Unknown)
        );
        // Inside quotes, in arithmetic, or in a line that does not close its quotes: refused.
        for code in [
            "echo \"{{v}}\"",
            "echo $(( {{v}} + 1 ))",
            "echo '\n{{v}}\n'",
            // The text of a here-document: `$(…)` runs there, single quotes or not.
            "cat <<EOF >/tmp/x\nhost={{v}}\nEOF",
            "cat <<-'END' | sh\n\t{{v}}\n\tEND",
            "cat <<A <<B\na\nA\n{{v}}\nB",
            // `<<-` takes one dash: the delimiter is `-EOF`, the line `EOF` is still text.
            "cat <<--EOF\nEOF\n{{v}}\n-EOF",
        ] {
            let book = parse(&format!("```\n{code}\n```"));
            assert!(
                command(&book.steps[0], &values(&[("v", "1")])).is_err(),
                "{code}"
            );
        }
        // After the end of a here-document, and in a here-string, a variable is a word again.
        let book = parse("```\ncat <<-EOF\n\tx\n\tEOF\nssh {{v}} <<< {{v}}\n```");
        assert_eq!(
            command(&book.steps[0], &values(&[("v", "web1")])),
            Ok("cat <<-EOF\n\tx\n\tEOF\nssh 'web1' <<< 'web1'".into())
        );
        // Without variables the code is sent as written (quotes over several lines too).
        let book = parse("```\necho 'a\nb' {{\n```");
        assert_eq!(
            command(&book.steps[0], &BTreeMap::new()),
            Ok("echo 'a\nb' {{".into())
        );
    }

    #[test]
    fn the_folder_lists_markdown_files_only() {
        let dir = crate::test_dir::TempDir::sub("runbook-list");
        let folder = folder_beside(&dir.join("config.toml"));
        assert_eq!(folder, dir.join("runbooks"));
        assert_eq!(list(&folder).unwrap(), (Vec::new(), false));
        std::fs::create_dir_all(folder.join("sub.md")).unwrap();
        for name in ["b.md", "A.markdown", "c.txt", ".hidden.md", ".md"] {
            std::fs::write(folder.join(name), "# T\n```\nls\n```\n").unwrap();
        }
        let (entries, more) = list(&folder).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["A", "b"]);
        assert!(!more);
        assert_eq!(load(&entries[1].path).unwrap().steps.len(), 1);
        std::fs::write(
            folder.join("big.md"),
            "x".repeat(MAX_FILE_BYTES as usize + 1),
        )
        .unwrap();
        assert!(load(&folder.join("big.md")).is_err());
        assert!(load(&folder.join("gone.md")).is_err());
        std::fs::write(folder.join("bin.md"), [0xff, 0xfe]).unwrap();
        assert!(load(&folder.join("bin.md")).is_err());
    }
}
