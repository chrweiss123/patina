// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn step(text: &str, command: Option<&str>) -> StepSpec {
    StepSpec {
        text: text.to_owned(),
        command: command.map(str::to_owned),
    }
}

const PROVENANCE: &str = "Created with the AI assistant on 2026-12-31 from session 3.";

#[test]
fn a_runbook_draft_parses_back_to_its_steps() {
    let steps = [
        step("Check the service.", Some("systemctl status {{service}}")),
        step(
            "Look at the disk.",
            Some("df -h\ndu -xh /var | sort -h | tail"),
        ),
        step("Only a remark.", None),
    ];
    let text = runbook_markdown(
        "Restart the web service",
        &steps,
        &["ops".into(), "web, live".into()],
        PROVENANCE,
    )
    .unwrap();
    assert!(text.starts_with("# Restart the web service\n\n_Created with the AI assistant"));
    assert!(text.contains("Tags: ops, web live\n"));
    let book = runbook::parse(&text);
    assert!(book.problems.is_empty());
    assert_eq!(book.title, "Restart the web service");
    let codes: Vec<&str> = book.steps.iter().map(|s| s.code.as_str()).collect();
    assert_eq!(
        codes,
        [
            "systemctl status {{service}}",
            "df -h\ndu -xh /var | sort -h | tail"
        ]
    );
    assert_eq!(book.steps[0].variables, ["service"]);
    // What the checker accepts for the user's edit, it accepts here too.
    assert_eq!(
        check_runbook(&text).unwrap(),
        Checked {
            title: "Restart the web service".into(),
            steps: 2
        }
    );
}

#[test]
fn a_command_cannot_break_out_of_its_fence() {
    for command in [
        "echo ```",
        "cat <<'X'\n```\nX",
        "printf '````'\n``````\nrm -rf x",
        "~~~\n# not a heading",
        "```sh",
    ] {
        let text = runbook_markdown("T", &[step("s", Some(command))], &[], "").unwrap();
        let book = runbook::parse(&text);
        assert!(book.problems.is_empty(), "{command:?}");
        assert_eq!(book.steps.len(), 1, "{command:?}");
        assert_eq!(book.steps[0].code, command, "{command:?}");
    }
}

#[test]
fn text_that_looks_like_markup_stays_text() {
    let steps = [step("# Heading\n```\nrest ~~~", Some("true"))];
    let text = runbook_markdown("## Title ##", &steps, &["#x".into()], "```sh").unwrap();
    let book = runbook::parse(&text);
    assert_eq!(book.title, "Title");
    assert_eq!(book.steps.len(), 1);
    assert!(book.problems.is_empty());
    // Only the title is a heading.
    let headings = book
        .items
        .iter()
        .filter(|item| matches!(item, runbook::Item::Heading(..)))
        .count();
    assert_eq!(headings, 1);
}

#[test]
fn hidden_characters_and_missing_parts_are_refused() {
    let hidden = [step("s", Some("echo a\u{202e}b"))];
    assert!(runbook_markdown("T", &hidden, &[], "").is_err());
    let control = [step("s", Some("echo a\u{1b}[31mb"))];
    assert!(runbook_markdown("T", &control, &[], "").is_err());
    assert!(runbook_markdown("  ", &[step("s", Some("true"))], &[], "").is_err());
    assert!(runbook_markdown("T", &[step("only text", None)], &[], "").is_err());
    let long = [step("s", Some(&"x".repeat(runbook::MAX_STEP_BYTES + 1)))];
    assert!(runbook_markdown("T", &long, &[], "").is_err());
}

#[test]
fn a_draft_over_the_size_cap_is_refused() {
    let steps: Vec<StepSpec> = (0..40)
        .map(|n| {
            step(
                &"a".repeat(1000),
                Some(&format!("echo {n} {}", "b".repeat(1900))),
            )
        })
        .collect();
    let err = runbook_markdown("T", &steps, &[], "").unwrap_err();
    assert_eq!(err, crate::modules::ai::t("doc-too-large"));
    assert!(check_runbook(&"a".repeat(MAX_FILE + 1)).is_err());
}

#[test]
fn an_edit_is_checked_like_a_file_of_the_runbooks_folder() {
    assert!(check_runbook("# T\n\n```sh\ntrue\n```\n").is_ok());
    assert!(check_runbook("no title\n\n```sh\ntrue\n```\n").is_err());
    assert!(check_runbook("# T\n\njust text\n").is_err());
    // An unclosed block is a problem the parser reports: the file would lose that step.
    assert!(check_runbook("# T\n\n```sh\ntrue\n").is_err());
    assert!(check_runbook("# T\n\n```sh\ntr\u{200b}ue\n```\n").is_err());
}

#[test]
fn file_names_are_slugs() {
    assert_eq!(
        file_name("Restart the web service!"),
        "restart-the-web-service.md"
    );
    assert_eq!(file_name("../../etc/passwd"), "etc-passwd.md");
    assert_eq!(file_name("Ünï"), "n.md");
    assert_eq!(file_name("###"), "item.md");
}

#[test]
fn a_host_note_is_an_entry_for_one_host() {
    let entry = host_note_entry("web01", "Disk fills\nevery Monday.", PROVENANCE, &[]).unwrap();
    assert_eq!(entry.name, "AI note: web01");
    assert_eq!(entry.scope.hosts, ["web01"]);
    assert!(entry
        .text
        .starts_with("Disk fills\nevery Monday.\n\nCreated with"));
    assert!(entry.usable());
    // A second note for the host gets another name.
    let taken = [entry.name.clone(), "AI note: web01 2".to_owned()];
    let second = host_note_entry("web01", "More.", PROVENANCE, &taken).unwrap();
    assert_eq!(second.name, "AI note: web01 3");
    // Patterns, blanks and nothing are no host; an empty note is no note.
    for bad in ["*", "web-*", "web 01", "a,b", "", "[::1]x?"] {
        assert!(host_note_entry(bad, "x", "", &[]).is_err(), "{bad:?}");
    }
    assert!(host_note_entry("web01", " \n ", "", &[]).is_err());
    assert!(host_note_entry("web01", &"x".repeat(9000), "", &[]).is_err());
}

#[test]
fn secrets_are_replaced_before_anything_is_stored() {
    let (text, count) = redact("export API_TOKEN=abcdef0123456789abcdef0123456789\nuptime\n");
    assert!(count >= 1);
    assert!(!text.contains("abcdef0123456789"), "{text}");
    assert!(text.contains("uptime"));
    let (same, none) = redact("df -h\n");
    assert_eq!((same.as_str(), none), ("df -h\n", 0));
}

#[test]
fn the_transcript_skips_the_system_prompt_and_keeps_the_newest() {
    let message = |role, content: &str| ChatMessage {
        role,
        content: content.to_owned(),
    };
    let messages = vec![
        message(Role::System, "SECRET SYSTEM PROMPT"),
        message(Role::User, "Task: why is the disk full?"),
        message(Role::Assistant, "Reading the pane."),
        message(Role::User, "Tool results:\nread_pane: ..."),
        message(Role::Assistant, "Because of /var/log."),
    ];
    let all = transcript(&messages, MAX_TRANSCRIPT);
    assert!(!all.contains("SYSTEM"));
    assert!(all.starts_with("User: Task: why is the disk full?"));
    assert!(all.contains("Tools: Tool results:"));
    assert!(all.ends_with("AI: Because of /var/log."));
    // Small cap: the task and the newest answer stay, the middle is counted.
    let mut many = messages.clone();
    for n in 0..200 {
        many.push(message(
            Role::Assistant,
            &format!("answer {n} {}", "x".repeat(900)),
        ));
    }
    let cut = transcript(&many, 8000);
    assert!(cut.len() <= 8000, "{}", cut.len());
    assert!(cut.starts_with("User: Task:"));
    assert!(cut.contains("messages left out"));
    assert!(cut.ends_with(&"x".repeat(900)));
    assert!(cut.contains("answer 199"));
    assert!(!cut.contains("answer 0 "));
    assert_eq!(transcript(&[], 100), "");
}
