// SPDX-License-Identifier: GPL-3.0-or-later
//! The fuzz targets on a stable toolchain, without libFuzzer: every seed and every saved
//! regression input, plus a few hundred simple mutations of each seed (a fixed sequence,
//! so a failure repeats). A quick check that the targets and their checks hold before CI
//! fuzzes them for real:
//!
//! `RUSTFLAGS="--cfg fuzzing" cargo test --manifest-path fuzz/Cargo.toml`
//!
//! `FUZZ_ROUNDS=<n>` sets the number of mutations per seed.

use std::fs;
use std::path::Path;

/// Mutations per seed unless `FUZZ_ROUNDS` says otherwise.
const ROUNDS: usize = 300;

fn rounds() -> usize {
    std::env::var("FUZZ_ROUNDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(ROUNDS)
}

/// A small xorshift generator: the same sequence on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// Inserts, removes, overwrites or duplicates a few bytes.
fn mutate(rng: &mut Rng, input: &[u8]) -> Vec<u8> {
    const INTERESTING: &[&[u8]] = &[
        b"\x1b", b"\x1b]", b"\x07", b"\x1b\\", b"\n", b"\"", b"[", b"]", b"=", b"#", b"\0",
        b"\xff", b"0", b"-1",
    ];
    let mut out = input.to_vec();
    for _ in 0..1 + rng.below(4) {
        let at = rng.below(out.len() + 1);
        match rng.below(5) {
            0 if !out.is_empty() => {
                let end = (at + 1 + rng.below(8)).min(out.len());
                out.drain(at.min(end)..end);
            }
            1 => {
                let piece = INTERESTING[rng.below(INTERESTING.len())];
                out.splice(at..at, piece.iter().copied());
            }
            2 if at < out.len() => out[at] = rng.next() as u8,
            3 if !out.is_empty() => {
                let start = rng.below(out.len());
                let end = (start + 1 + rng.below(32)).min(out.len());
                let copy = out[start..end].to_vec();
                out.splice(at..at, copy);
            }
            _ => out.insert(at, rng.next() as u8),
        }
    }
    out
}

fn inputs(dir: &Path) -> Vec<Vec<u8>> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    files
        .iter()
        .map(|path| fs::read(path).expect("readable input"))
        .collect()
}

fn run(target: &str, entry: fn(&[u8])) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let seeds = inputs(&root.join("corpus").join(target));
    assert!(!seeds.is_empty(), "no seeds for {target}");
    for input in inputs(&root.join("regressions").join(target)) {
        entry(&input);
    }
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ target.len() as u64);
    let rounds = rounds();
    for seed in &seeds {
        entry(seed);
        let mut current = seed.clone();
        for _ in 0..rounds {
            current = mutate(&mut rng, &current);
            entry(&current);
            if rng.below(8) == 0 {
                current = seed.clone();
            }
        }
    }
}

#[test]
fn terminal() {
    run("terminal", patina_fuzz::terminal);
}

#[test]
fn blocks() {
    run("blocks", patina_fuzz::blocks);
}

#[test]
fn config() {
    run("config", patina_fuzz::config_toml);
}

#[test]
fn session() {
    run("session", patina_fuzz::session_json);
}

#[test]
fn run_marker() {
    run("run_marker", patina_fuzz::run_marker);
}

#[test]
fn hosts() {
    run("hosts", patina_fuzz::hosts_toml);
}

#[test]
fn snippets() {
    run("snippets", patina_fuzz::snippets_toml);
}

#[test]
fn rules_toml() {
    run("rules_toml", patina_fuzz::rules_toml);
}

#[test]
fn classify() {
    run("classify", patina_fuzz::classify_command);
}

#[test]
fn ai_reply() {
    run("ai_reply", patina_fuzz::ai_reply);
}

#[test]
fn search_index() {
    run("search_index", patina_fuzz::search_index);
}

#[test]
fn tunnels_toml() {
    run("tunnels_toml", patina_fuzz::tunnels_toml);
}

#[test]
fn serial_profile() {
    run("serial_profile", patina_fuzz::serial_profile);
}

#[test]
fn workspace_file() {
    run("workspace_file", patina_fuzz::workspace_file);
}

#[test]
fn wireguard_conf() {
    run("wireguard_conf", patina_fuzz::wireguard_conf);
}

#[test]
fn editor_input() {
    run("editor_input", patina_fuzz::editor_input);
}

#[test]
fn rule_placeholders() {
    run("rule_placeholders", patina_fuzz::rule_placeholders);
}

#[test]
fn layouts() {
    run("layouts", patina_fuzz::layouts_toml);
}

#[test]
fn theme() {
    run("theme", patina_fuzz::theme_file);
}

#[test]
fn host_list() {
    run("host_list", patina_fuzz::host_list);
}

#[test]
fn ssh_options() {
    run("ssh_options", patina_fuzz::ssh_options);
}

#[test]
fn link_guard() {
    run("link_guard", patina_fuzz::link_guard);
}

#[test]
fn chord() {
    run("chord", patina_fuzz::chord);
}

#[test]
fn prompt() {
    run("prompt", patina_fuzz::prompt);
}

#[test]
fn ioc_list() {
    run("ioc_list", patina_fuzz::ioc_list);
}

#[test]
fn preview_markdown() {
    run("preview_markdown", patina_fuzz::preview_markdown);
}

#[test]
fn preview_structured() {
    run("preview_structured", patina_fuzz::preview_structured);
}

#[test]
fn timestamp() {
    run("timestamp", patina_fuzz::timestamp);
}

#[test]
fn tzif() {
    run("tzif", patina_fuzz::tzif);
}

#[test]
fn kdbx() {
    run("kdbx", patina_fuzz::kdbx);
}

#[test]
fn vault() {
    run("vault", patina_fuzz::vault);
}

#[test]
fn vault2() {
    run("vault2", patina_fuzz::vault2);
}

#[test]
fn ai_doc() {
    run("ai_doc", patina_fuzz::ai_doc);
}

#[test]
fn vault_keys() {
    run("vault_keys", patina_fuzz::vault_keys);
}

#[test]
fn vault_factors() {
    run("vault_factors", patina_fuzz::vault_factors);
}

#[test]
fn instance() {
    run("instance", patina_fuzz::instance_request);
}

#[test]
fn session_protocol() {
    run("session_protocol", patina_fuzz::session_protocol);
}

#[test]
fn kitty_keys() {
    run("kitty_keys", patina_fuzz::kitty_keys);
}

#[test]
fn kitty_graphics() {
    run("kitty_graphics", patina_fuzz::kitty_graphics);
}

#[test]
fn sixel() {
    run("sixel", patina_fuzz::sixel);
}

#[test]
fn meter() {
    run("meter", patina_fuzz::meter);
}

#[test]
fn text_tools() {
    run("text_tools", patina_fuzz::text_tools);
}

#[test]
fn lua_script_load() {
    run("lua_script_load", patina_fuzz::lua_script_load);
}

#[test]
fn plugin7_manifest() {
    run("plugin7_manifest", patina_fuzz::plugin7_manifest);
}

#[test]
fn plugin7_target() {
    run("plugin7_target", patina_fuzz::plugin7_target);
}

#[test]
fn plugin7_archive() {
    run("plugin7_archive", patina_fuzz::plugin7_archive);
}

#[test]
fn layout_json() {
    run("layout_json", patina_fuzz::layout_json);
}

#[test]
fn compare_output() {
    run("compare_output", patina_fuzz::compare_output);
}

#[test]
fn broadcast_filter() {
    run("broadcast_filter", patina_fuzz::broadcast_filter);
}

#[test]
fn export_file() {
    run("export_file", patina_fuzz::export_file);
}

#[test]
fn plugin_counter() {
    run("plugin_counter", patina_fuzz::plugin_counter);
}

#[test]
fn plugin_patina_args() {
    run("plugin_patina_args", patina_fuzz::plugin_patina_args);
}

#[test]
fn plugin_card_args() {
    run("plugin_card_args", patina_fuzz::plugin_card_args);
}

#[test]
fn plugin_repos() {
    run("plugin_repos", patina_fuzz::plugin_repos);
}

#[test]
fn plugin_store() {
    run("plugin_store", patina_fuzz::plugin_store);
}

#[test]
fn system_state() {
    run("system_state", patina_fuzz::system_state);
}

#[test]
fn host_info() {
    run("host_info", patina_fuzz::host_info);
}

#[test]
fn library_manifest() {
    run("library_manifest", patina_fuzz::library_manifest);
}

#[test]
fn library_conflict() {
    run("library_conflict", patina_fuzz::library_conflict);
}

#[test]
fn policy() {
    run("policy", patina_fuzz::policy_toml);
}

#[test]
fn bars_toml() {
    run("bars_toml", patina_fuzz::bars_toml);
}

#[test]
fn modules_toml() {
    run("modules_toml", patina_fuzz::modules_toml);
}

#[test]
fn inventory_json() {
    run("inventory_json", patina_fuzz::inventory_json);
}

#[test]
fn rights_toml() {
    run("rights_toml", patina_fuzz::rights_toml);
}

#[test]
fn evidence_log() {
    run("evidence_log", patina_fuzz::evidence_log);
}

#[test]
fn redact() {
    run("redact", patina_fuzz::redact);
}

#[test]
fn tmux_control() {
    run("tmux_control", patina_fuzz::tmux_control);
}

#[test]
fn table_parser() {
    run("table_parser", patina_fuzz::table_parser);
}

#[test]
fn case_file() {
    run("case_file", patina_fuzz::case_file);
}

#[test]
fn runbook_parser() {
    run("runbook_parser", patina_fuzz::runbook_parser);
}

#[test]
fn sftp_replies() {
    run("sftp_replies", patina_fuzz::sftp_replies);
}

#[test]
fn link_protocol() {
    run("link_protocol", patina_fuzz::link_protocol);
}

#[test]
fn hybrid_crypto() {
    run("hybrid_crypto", patina_fuzz::hybrid_crypto);
}

#[test]
fn link_handshake() {
    run("link_handshake", patina_fuzz::link_handshake);
}

#[test]
fn link_pairing() {
    run("link_pairing", patina_fuzz::link_pairing);
}

#[test]
fn team_entry() {
    run("team_entry", patina_fuzz::team_entry);
}

#[test]
fn team_wire() {
    run("team_wire", patina_fuzz::team_wire);
}

#[test]
fn share_messages() {
    run("share_messages", patina_fuzz::share_messages);
}

#[test]
fn shell_messages() {
    run("shell_messages", patina_fuzz::shell_messages);
}

#[test]
fn confluence_storage() {
    run("confluence_storage", patina_fuzz::confluence_storage);
}

#[test]
fn relays_toml() {
    run("relays_toml", patina_fuzz::relays_toml);
}

#[test]
fn relay_invite() {
    run("relay_invite", patina_fuzz::relay_invite);
}

#[test]
fn when_expr() {
    run("when_expr", patina_fuzz::when_expr);
}

#[test]
fn mark_pattern() {
    run("mark_pattern", patina_fuzz::mark_pattern);
}

#[test]
fn bar_layout() {
    run("bar_layout", patina_fuzz::bar_layout);
}

#[test]
fn fluent_text() {
    run("fluent_text", patina_fuzz::fluent_text);
}

#[test]
fn settings_file() {
    run("settings_file", patina_fuzz::settings_file);
}

#[test]
fn ssh_config() {
    run("ssh_config", patina_fuzz::ssh_config);
}

#[test]
fn core_chord() {
    run("core_chord", patina_fuzz::core_chord);
}

#[test]
fn core_args() {
    run("core_args", patina_fuzz::core_args);
}

#[test]
fn decoder() {
    run("decoder", patina_fuzz::decoder);
}

#[test]
fn ioc_search() {
    run("ioc_search", patina_fuzz::ioc_search);
}
