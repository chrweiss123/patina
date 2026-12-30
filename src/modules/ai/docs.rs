// SPDX-License-Identifier: GPL-3.0-or-later
//! Documentation from command blocks: what is sent to the AI provider for a runbook or a wiki
//! article, how its answer is checked, and where it may be saved. Pure data and logic; the card
//! is `docs_card.rs`, the application's side `docs_app.rs`, the optional upload `upload.rs`.
//!
//! Only the blocks the user ticks are sent: each as its command, exit code and output, the
//! output cut to [`MAX_OUTPUT_BYTES`]. The card shows exactly this text with its size before
//! anything leaves.
//!
//! A runbook must be one Patina reads (`runbook::parse`) without leaving out a step; otherwise
//! the card shows the problems and does not save it as a runbook. Models like to wrap a whole
//! Markdown answer in one code block, which would make the whole runbook a single step: that
//! outer fence is taken off first ([`unwrap_fence`]).

use std::path::{Path, PathBuf};

use super::client::{ChatMessage, Role};
use crate::blocks::BlockId;
use crate::i18n::{fill, tr};
use crate::runbook::{self, Problem};

/// The newest finished blocks of a pane the card lists.
pub const MAX_BLOCKS: usize = 50;
/// The most output of one block that is sent.
pub const MAX_OUTPUT_BYTES: usize = 8 << 10;
/// Longest title, in characters.
pub const MAX_TITLE_CHARS: usize = 120;
/// Longest file name of a runbook (without `.md`), in characters.
pub const MAX_NAME_CHARS: usize = 80;
/// Longest path typed into the path field.
pub const MAX_PATH: usize = 4096;

/// What is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A Patina runbook: headings, text and fenced code blocks as steps.
    Runbook,
    /// A wiki article in Markdown (BookStack, Confluence).
    Wiki,
}

impl Kind {
    fn instructions(self) -> &'static str {
        match self {
            Kind::Runbook => {
                "You write a runbook for Patina, a terminal emulator, from command blocks the user \
                 ran (command, exit code, output). Patina runs each fenced code block of a runbook \
                 as one step, after asking the user. Write Markdown and use only this subset: one \
                 level 1 heading with the title, further headings (## and deeper), paragraphs, and \
                 fenced code blocks (```sh). Every command to run is its own fenced code block, with \
                 a short paragraph before it that says what it does and what to check in its output. \
                 Use the commands of the blocks; leave out failed attempts that a later block \
                 corrects. Values that change from one run to the next may be placeholders like \
                 {{host}}, never inside quotes. No lists, no tables, no other code blocks, no output \
                 in code blocks. Never write passwords, tokens or keys; use placeholders instead. \
                 Answer with the runbook only, not wrapped in a code block."
            }
            Kind::Wiki => {
                "You write a wiki article (Markdown for BookStack or Confluence) from command blocks \
                 the user ran (command, exit code, output). Explain the task, the steps in order with \
                 their commands in fenced code blocks with a language, what to check in the output \
                 (quote only the lines that matter), and the problems met on the way and how they \
                 were solved. Headings, paragraphs, lists and tables are fine. Never write passwords, \
                 tokens or keys; use placeholders instead. Answer with the article only, not wrapped \
                 in a code block."
            }
        }
    }
}

/// One block as the card lists it and as it would be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub block: BlockId,
    /// The command as typed (empty if unknown).
    pub command: String,
    pub exit: Option<i32>,
    /// The output, at most [`MAX_OUTPUT_BYTES`].
    pub output: String,
    /// The output was longer and is cut.
    pub cut: bool,
    /// Ticked: it is sent.
    pub chosen: bool,
}

impl Entry {
    /// How the block is sent: command, exit code and output.
    pub fn text(&self) -> String {
        let mut out = format!("$ {}\n", self.command);
        match self.exit {
            Some(code) => out += &format!("Exit code: {code}\n"),
            None => out += "Exit code: unknown\n",
        }
        if self.output.trim().is_empty() {
            out += "(no output)\n";
        } else {
            out += "Output:\n````text\n";
            out += self.output.trim_end();
            out += "\n````\n";
            if self.cut {
                out += "(output cut)\n";
            }
        }
        out
    }
}

/// The text of the user's message: the title and the chosen blocks, oldest first.
pub fn user_text(title: &str, entries: &[Entry]) -> String {
    let mut out = String::new();
    let title = title.trim();
    if !title.is_empty() {
        out += &format!("Title: {title}\n\n");
    }
    out += "Command blocks, oldest first:\n";
    for (number, entry) in entries.iter().filter(|entry| entry.chosen).enumerate() {
        out += &format!("\n### Block {}\n", number + 1);
        out += &entry.text();
    }
    out
}

/// What is sent: the instructions for `kind` and the user's text.
pub fn messages(kind: Kind, title: &str, entries: &[Entry]) -> Vec<ChatMessage> {
    let mut system = kind.instructions().to_owned();
    if crate::i18n::language() == crate::i18n::Lang::De {
        system += " Write in German.";
    }
    vec![
        ChatMessage {
            role: Role::System,
            content: system,
        },
        ChatMessage {
            role: Role::User,
            content: user_text(title, entries),
        },
    ]
}

/// The answer without a fence around all of it (```` ```markdown … ``` ````); anything else
/// stays as it is. A bare ```` ``` ```` counts as a wrapper only with no fence inside (else it
/// opened a code block of its own); one marked `markdown` or `md` may hold code blocks.
pub fn unwrap_fence(answer: &str) -> String {
    let trimmed = answer.trim();
    let Some((first, rest)) = trimmed.split_once('\n') else {
        return answer.to_owned();
    };
    let Some(lang) = first.trim_end().strip_prefix("```") else {
        return answer.to_owned();
    };
    let marked = matches!(lang.trim(), "md" | "markdown");
    if !marked && !lang.trim().is_empty() {
        return answer.to_owned();
    }
    let Some(body) = rest.trim_end().strip_suffix("```") else {
        return answer.to_owned();
    };
    let inner = body
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    if !body.is_empty() && !body.ends_with('\n') || (inner > 0 && !marked) || inner % 2 == 1 {
        return answer.to_owned();
    }
    body.trim_matches('\n').to_owned() + "\n"
}

/// Why a runbook cannot be saved as one: the problems as sentences (empty: it can).
pub fn runbook_problems(text: &str) -> Vec<String> {
    let book = runbook::parse(text);
    let mut problems = book.problem_lines();
    if book.steps.is_empty()
        && !book
            .problems
            .keys()
            .any(|problem| *problem != Problem::TooManyTexts)
    {
        problems
            .push(crate::modules::ai::t("the-runbook-has-no-steps-fenced-code-blocks").to_owned());
    }
    if text.len() as u64 > runbook::MAX_FILE_BYTES {
        problems.push(crate::modules::ai::t("the-runbook-is-larger-than-patina-reads").to_owned());
    }
    problems
}

/// "3 steps" for a runbook that has no problems.
pub fn steps_text(text: &str) -> String {
    crate::modules::ai::tn("count-steps", runbook::parse(text).steps.len())
}

/// Why a file name or path is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    /// Too long, or a character that does not belong in a file name.
    Invalid,
    /// The path does not end in `.md`, `.markdown` or `.xhtml`.
    NotMarkdown,
    /// Not an absolute path (or `~/…`).
    NotAbsolute,
}

impl NameError {
    pub fn message(self) -> &'static str {
        match self {
            NameError::Empty => crate::modules::ai::t("type-a-name-first"),
            NameError::Invalid => crate::modules::ai::t("this-name-cannot-be-a-file-name"),
            NameError::NotMarkdown => {
                crate::modules::ai::t("the-file-must-end-in-md-markdown-or-xhtml")
            }
            NameError::NotAbsolute => crate::modules::ai::t("type-a-full-path-starting-with-or"),
        }
    }
}

/// The file of a runbook named `name` in `folder` (`name.md`; a name that ends in `.md`
/// already keeps it). Never a path outside the folder, never a hidden file.
pub fn runbook_path(folder: &Path, name: &str) -> Result<PathBuf, NameError> {
    let name = name.trim();
    let stem = name
        .strip_suffix(".md")
        .or_else(|| name.strip_suffix(".markdown"))
        .unwrap_or(name);
    if stem.is_empty() {
        return Err(NameError::Empty);
    }
    let bad = stem.chars().count() > MAX_NAME_CHARS
        || stem.starts_with('.')
        || stem
            .chars()
            .any(|c| c == '/' || c == '\\' || crate::cleantext::is_hidden(c));
    if bad {
        return Err(NameError::Invalid);
    }
    Ok(folder.join(format!("{stem}.md")))
}

/// A path the user typed for any Markdown file: absolute or under `~/`, ending in `.md` or
/// `.markdown`, or `.xhtml` for the storage format of Confluence ([`is_storage_path`]).
pub fn markdown_path(typed: &str, home: Option<&Path>) -> Result<PathBuf, NameError> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err(NameError::Empty);
    }
    if typed.len() > MAX_PATH || typed.chars().any(|c| c.is_control()) {
        return Err(NameError::Invalid);
    }
    let path = match (typed.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        (Some(_), None) => return Err(NameError::NotAbsolute),
        (None, _) if typed.starts_with('/') => PathBuf::from(typed),
        (None, _) => return Err(NameError::NotAbsolute),
    };
    let lower = typed.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".xhtml")) {
        return Err(NameError::NotMarkdown);
    }
    let name_ok = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| !name.starts_with('.'));
    if !name_ok {
        return Err(NameError::Invalid);
    }
    Ok(path)
}

/// Whether `path` is for the storage format of Confluence (it ends in `.xhtml`).
pub fn is_storage_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xhtml"))
}

/// A file name for `title`: the title on one line without slashes and leading dots, or
/// `fallback`. (The title's words stay as they are, so presentation mode still finds them.)
pub fn name_for(title: &str, fallback: &str) -> String {
    let line = crate::cleantext::one_line(title).replace(['/', '\\'], " ");
    let name: String = line
        .trim_start_matches(['.', ' '])
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let name = name.trim();
    if name.is_empty() {
        fallback.to_owned()
    } else {
        name.to_owned()
    }
}

/// The title of the text: its first level 1 heading, else `fallback`.
pub fn title_of(text: &str, fallback: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(|title| crate::cleantext::one_line_max(title.trim(), MAX_TITLE_CHARS))
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

/// "12.3 KB" (what the preview says about sizes).
pub fn size_text(bytes: usize) -> String {
    if bytes < 1024 {
        fill(tr("{count} bytes"), &[("count", &bytes.to_string())])
    } else {
        crate::modules::ai::ta(
            "size-kb",
            &[("size", &format!("{:.1}", bytes as f64 / 1024.0))],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(command: &str, output: &str, chosen: bool) -> Entry {
        Entry {
            block: 1,
            command: command.into(),
            exit: Some(0),
            output: output.into(),
            cut: false,
            chosen,
        }
    }

    #[test]
    fn only_chosen_blocks_are_sent_with_command_exit_and_output() {
        let entries = [
            entry("df -h", "/dev/sda1 100%\n", true),
            entry("cat secret.txt", "hunter2\n", false),
            Entry {
                exit: Some(1),
                cut: true,
                ..entry("journalctl -u nginx", "failed\n", true)
            },
        ];
        let text = user_text("Disk full", &entries);
        assert!(text.starts_with("Title: Disk full\n"));
        assert!(text.contains(
            "### Block 1\n$ df -h\nExit code: 0\nOutput:\n````text\n/dev/sda1 100%\n````"
        ));
        assert!(text.contains("### Block 2\n$ journalctl -u nginx\nExit code: 1"));
        assert!(text.contains("(output cut)"));
        assert!(!text.contains("hunter2") && !text.contains("secret.txt"));
        let sent = messages(Kind::Runbook, "", &entries);
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].role, Role::System);
        assert!(sent[0].content.contains("runbook"));
        assert!(!sent[1].content.contains("Title:"));
    }

    #[test]
    fn a_fence_around_the_whole_answer_comes_off() {
        let wrapped = "```markdown\n# T\n\nText\n```\n";
        assert_eq!(unwrap_fence(wrapped), "# T\n\nText\n");
        let with_steps = "```md\n# T\n\n```sh\nls\n```\n```";
        assert_eq!(unwrap_fence(with_steps), "# T\n\n```sh\nls\n```\n");
        let bare = "```\n# T\n```";
        assert_eq!(unwrap_fence(bare), "# T\n");
        // A code block of its own is no wrapper.
        let step = "```sh\nls\n```\n\n```sh\npwd\n```";
        assert_eq!(unwrap_fence(step), step);
        let plain = "# T\n\n```sh\nls\n```\n";
        assert_eq!(unwrap_fence(plain), plain);
        assert_eq!(unwrap_fence("```"), "```");
    }

    #[test]
    fn a_runbook_with_left_out_steps_or_none_has_problems() {
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert!(runbook_problems("# T\n\nCheck:\n\n```sh\ndf -h\n```\n").is_empty());
        assert_eq!(steps_text("```sh\nls\n```\n```sh\npwd\n```\n"), "2 steps");
        let unclosed = runbook_problems("# T\n\n```sh\ndf -h\n");
        assert_eq!(unclosed.len(), 1, "{unclosed:?}");
        assert!(unclosed[0].contains("not closed"));
        let none = runbook_problems("# T\n\nJust text.\n");
        assert_eq!(none, ["The runbook has no steps (fenced code blocks)."]);
        assert!(!runbook_problems("```sh\necho \u{200b}hidden\n```\n").is_empty());
    }

    #[test]
    fn runbook_names_stay_in_the_folder() {
        let folder = Path::new("/c/runbooks");
        assert_eq!(
            runbook_path(folder, " Restart nginx "),
            Ok(folder.join("Restart nginx.md"))
        );
        assert_eq!(runbook_path(folder, "x.md"), Ok(folder.join("x.md")));
        assert_eq!(runbook_path(folder, ""), Err(NameError::Empty));
        assert_eq!(runbook_path(folder, ".md"), Err(NameError::Empty));
        for bad in [
            "../etc/passwd",
            "a/b",
            ".hidden",
            "a\u{7}b",
            &"x".repeat(81),
        ] {
            assert_eq!(runbook_path(folder, bad), Err(NameError::Invalid), "{bad}");
        }
    }

    #[test]
    fn markdown_paths_are_absolute_and_end_in_md() {
        let home = Path::new("/home/u");
        assert_eq!(
            markdown_path("~/docs/a.md", Some(home)),
            Ok(PathBuf::from("/home/u/docs/a.md"))
        );
        assert_eq!(
            markdown_path("/tmp/B.Markdown", None),
            Ok(PathBuf::from("/tmp/B.Markdown"))
        );
        assert_eq!(
            markdown_path("a.md", Some(home)),
            Err(NameError::NotAbsolute)
        );
        assert_eq!(markdown_path("~/a.md", None), Err(NameError::NotAbsolute));
        assert_eq!(
            markdown_path("/tmp/a.txt", None),
            Err(NameError::NotMarkdown)
        );
        assert_eq!(markdown_path("/tmp/.md", None), Err(NameError::Invalid));
        let storage = markdown_path("/tmp/page.XHTML", None).expect("a Confluence file");
        assert!(is_storage_path(&storage));
        assert!(!is_storage_path(Path::new("/tmp/a.md")));
        assert_eq!(markdown_path("  ", None), Err(NameError::Empty));
    }

    #[test]
    fn names_and_titles_come_from_the_text() {
        assert_eq!(name_for("Restart nginx/prod", "doc"), "Restart nginx prod");
        assert_eq!(name_for(" ..hidden\tname ", "doc"), "hidden name");
        assert_eq!(name_for("  ", "doc"), "doc");
        let folder = Path::new("/r");
        assert!(runbook_path(folder, &name_for(&"x/".repeat(99), "doc")).is_ok());
        assert_eq!(title_of("intro\n# Disk full\n", "x"), "Disk full");
        assert_eq!(title_of("no heading", "x"), "x");
        crate::i18n::set_language(crate::i18n::Lang::En);
        assert_eq!(size_text(10), "10 bytes");
        assert_eq!(size_text(2048), "2.0 KB");
    }
}
