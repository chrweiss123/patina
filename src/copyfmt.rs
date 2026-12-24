// SPDX-License-Identifier: GPL-3.0-or-later
//! Copied text as a Markdown code block ("Copy as Markdown"): a selection as it is, a
//! command block as a shell session (`console`, the command after `$ `), which GitHub and
//! GitLab render with the prompt set apart.

/// The length of the longest run of backticks in `text`.
pub fn longest_backtick_run(text: &str) -> usize {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    longest
}

/// A fence of backticks longer than any run of backticks in `text` (at least three), so the
/// text cannot end the block early.
pub fn fence_for(text: &str) -> String {
    "`".repeat((longest_backtick_run(text) + 1).max(3))
}

/// `text` in a fenced code block with the language hint `lang` (may be empty). Line ends
/// inside stay as they are; the block ends without a line break after the closing fence.
pub fn markdown_block(text: &str, lang: &str) -> String {
    let body = text.trim_end_matches(['\n', '\r']);
    let fence = fence_for(body);
    format!("{fence}{lang}\n{body}\n{fence}")
}

/// A command and its output as a shell session block: `$ command`, then the output (if any).
pub fn console_block(command: &str, output: &str) -> String {
    let output = output.trim_end_matches(['\n', '\r']);
    let session = if output.is_empty() {
        format!("$ {command}")
    } else {
        format!("$ {command}\n{output}")
    };
    markdown_block(&session, "console")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fence_is_longer_than_any_backticks_inside() {
        assert_eq!(fence_for(""), "```");
        assert_eq!(fence_for("a `b` c"), "```");
        assert_eq!(fence_for("```rust\nx\n```"), "````");
        assert_eq!(fence_for("x ```` y"), "`````");
    }

    #[test]
    fn blocks_have_the_exact_form() {
        assert_eq!(markdown_block("ls -la\n", ""), "```\nls -la\n```");
        assert_eq!(markdown_block("", ""), "```\n\n```");
        assert_eq!(markdown_block("a\r\nb", ""), "```\na\r\nb\n```");
        assert_eq!(
            markdown_block("say ```hi```", ""),
            "````\nsay ```hi```\n````"
        );
        assert_eq!(
            console_block("echo hi", "hi\n"),
            "```console\n$ echo hi\nhi\n```"
        );
        assert_eq!(console_block("true", ""), "```console\n$ true\n```");
        assert_eq!(
            console_block("for i in 1 2\n> do echo $i; done", "1\n2"),
            "```console\n$ for i in 1 2\n> do echo $i; done\n1\n2\n```"
        );
    }
}
