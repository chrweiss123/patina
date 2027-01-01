// SPDX-License-Identifier: GPL-3.0-or-later
//! The parsers of files and messages from outside, once more with inputs made to be slow:
//! the largest the readers take, nested as deep as they can be, with a million tiny entries or
//! one line of many megabytes. Every entry point must end within a generous deadline (a
//! quadratic parser takes minutes on these, not seconds) and must not panic.
//!
//! `RUSTFLAGS="--cfg fuzzing" cargo test --manifest-path fuzz/Cargo.toml --test hostile`

use std::time::{Duration, Instant};

/// The inputs: (name, bytes), about a megabyte each: below what the readers take (their limits
/// are 64 KiB to 16 MiB), and enough to show a parser that is quadratic.
fn shapes() -> Vec<(&'static str, Vec<u8>)> {
    const MIB: usize = 1 << 20;
    let rep = |piece: &str, bytes: usize| piece.repeat(bytes / piece.len().max(1)).into_bytes();
    let lines = |f: &dyn Fn(usize) -> String, n: usize| {
        (0..n).map(|i| f(i) + "\n").collect::<String>().into_bytes()
    };
    vec![
        ("brackets-open", rep("[", MIB)),
        ("braces-open", rep("{", MIB)),
        ("json-arrays", rep("[[[[[[[[", MIB)),
        ("json-objects", rep("{\"a\":", MIB)),
        ("toml-inline-nest", rep("a = [{a = [", MIB / 2)),
        ("toml-dotted", {
            let mut s = rep("a.", MIB / 2);
            s.extend(b"b = 1\n");
            s
        }),
        ("toml-many-keys", lines(&|i| format!("k{i} = {i}"), 50_000)),
        (
            "toml-many-tables",
            lines(&|i| format!("[t{i}]\nx = 1"), 40_000),
        ),
        (
            "toml-many-array-tables",
            lines(&|i| format!("[[a]]\nn = {i}"), 40_000),
        ),
        (
            "toml-one-table-many-subtables",
            lines(&|i| format!("[a.b{i}.c]"), 25_000),
        ),
        ("toml-long-string", {
            let mut s = b"a = \"".to_vec();
            s.extend(rep("x", MIB));
            s.extend(b"\"\n");
            s
        }),
        ("toml-long-multiline", {
            let mut s = b"a = \"\"\"\n".to_vec();
            s.extend(rep("line\n", MIB));
            s.extend(b"\"\"\"\n");
            s
        }),
        ("one-long-line", rep("a ", MIB)),
        ("many-empty-lines", rep("\n", MIB)),
        ("many-hashes", rep("#", MIB)),
        ("md-emphasis", rep("*a _b ", MIB / 2)),
        ("md-links", rep("[a](", MIB / 2)),
        ("md-ticks", rep("`", MIB / 2)),
        ("md-quotes", rep("> ", MIB / 2)),
        (
            "md-list-nest",
            lines(&|i| format!("{}- x", " ".repeat((i % 200) * 2)), 25_000),
        ),
        ("md-table", lines(&|i| format!("| {i} | b | c |"), 25_000)),
        ("md-images", rep("![a](x.png)", MIB / 2)),
        (
            "yaml-anchors",
            lines(
                &|i| {
                    format!(
                        "a{i}: &x{i} [*x{}, *x{}]",
                        i.saturating_sub(1),
                        i.saturating_sub(1)
                    )
                },
                40,
            ),
        ),
        (
            "yaml-nest",
            lines(&|i| format!("{}- a", " ".repeat(i % 5000)), 5000),
        ),
        ("csv-wide", {
            let mut s = rep("a,", MIB);
            s.push(b'\n');
            s
        }),
        (
            "ssh-include",
            rep("Include a\nHost a b c d e f g\n", MIB / 2),
        ),
        (
            "ssh-hosts",
            lines(&|i| format!("Host h{i}\n  HostName x{i}"), 2_000),
        ),
        ("quotes", rep("\"", MIB)),
        ("percent", rep("%", MIB)),
        ("pattern-star", rep("a*", MIB / 2)),
        ("backslashes", rep("\\", MIB)),
        ("escapes", rep("\\u0000\\ud800", MIB / 2)),
        ("cr-only", rep("\r", MIB)),
    ]
}

macro_rules! entries {
    ($($name:ident),* $(,)?) => {
        fn entries() -> Vec<(&'static str, fn(&[u8]))> {
            vec![$((stringify!($name), patina_fuzz::$name as fn(&[u8]))),*]
        }
    };
}

entries!(
    config_toml,
    session_json,
    inventory_json,
    hosts_toml,
    snippets_toml,
    layouts_toml,
    rights_toml,
    policy_toml,
    modules_toml,
    bars_toml,
    layout_json,
    settings_file,
    ssh_config,
    relays_toml,
    relay_invite,
    tunnels_toml,
    rules_toml,
    workspace_file,
    plugin_repos,
    plugin_store,
    preview_markdown,
    preview_structured,
    host_info,
    library_manifest,
    share_messages,
    team_wire,
    team_entry,
    plugin7_manifest,
    plugin7_archive,
    host_list,
    ssh_options,
    theme_file,
    serial_profile,
    wireguard_conf,
    search_index,
    case_file,
    evidence_log,
    export_file,
    ioc_list,
    runbook_parser,
    table_parser,
    fluent_text,
    when_expr,
    bar_layout,
    mark_pattern,
    link_protocol,
    session_protocol,
    shell_messages,
    sftp_replies,
    confluence_storage,
    ai_reply,
    classify_command,
    lua_script_load,
    plugin_counter,
    plugin_patina_args,
    plugin_card_args,
);

#[test]
fn hostile_shapes_end_in_time() {
    let limit = Duration::from_secs(
        std::env::var("HOSTILE_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(20),
    );
    let only = std::env::var("HOSTILE_ONLY").ok();
    let mut bad = Vec::new();
    for (shape, bytes) in shapes() {
        for (entry, run) in entries() {
            if only.as_deref().is_some_and(|only| only != entry) {
                continue;
            }
            let start = Instant::now();
            let (done, wait) = std::sync::mpsc::channel();
            let bytes = bytes.clone();
            // A parser that never ends keeps its thread: the test goes on and reports it.
            std::thread::Builder::new()
                .stack_size(8 << 20)
                .spawn(move || {
                    let ok = std::panic::catch_unwind(|| run(&bytes)).is_ok();
                    let _ = done.send(ok);
                })
                .unwrap();
            let answer = wait.recv_timeout(limit);
            let took = start.elapsed();
            if took > Duration::from_secs(3) {
                eprintln!("{entry} on {shape}: {took:?}");
            }
            match answer {
                Ok(true) => {}
                Ok(false) => bad.push(format!("{entry} on {shape}: panicked")),
                Err(_) => bad.push(format!("{entry} on {shape}: not ended after {limit:?}")),
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
