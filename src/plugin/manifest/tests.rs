// SPDX-License-Identifier: GPL-3.0-or-later
use super::*;
use std::path::PathBuf;

fn dir(kind: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata/plugin7/manifest")
        .join(kind)
}

fn files(kind: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(dir(kind))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .map(|p| {
            (
                p.file_stem().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    out.sort();
    out
}

/// `good/<name>.toml` reads and gives the facts of `good/<name>.summary` (run with
/// `PATINA_UPDATE_GOLDEN=1` to rewrite the summaries after a deliberate change).
#[test]
fn good_manifests_read_and_match_their_golden_summaries() {
    let all = files("good");
    assert!(all.len() >= 4);
    for (name, text) in all {
        let m = parse(&text).unwrap_or_else(|e| panic!("good/{name}: {e}"));
        let golden = dir("good").join(format!("{name}.summary"));
        if std::env::var_os("PATINA_UPDATE_GOLDEN").is_some() {
            std::fs::write(&golden, m.summary()).unwrap();
        }
        let want = std::fs::read_to_string(&golden).unwrap_or_else(|_| panic!("no {golden:?}"));
        assert_eq!(m.summary(), want, "good/{name}");
    }
}

/// `bad/<name>.toml` starts with `# expect: <text>`: the error says that, and says where.
#[test]
fn hostile_manifests_are_refused_with_a_message_that_says_what_to_fix() {
    let all = files("bad");
    assert!(all.len() >= 70, "{}", all.len());
    for (name, text) in all {
        let expect = text
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("# expect: "))
            .unwrap_or_else(|| panic!("bad/{name}: no expectation"));
        let e = parse(&text).expect_err(&name);
        let shown = e.to_string();
        assert!(
            shown.contains(expect),
            "bad/{name}: {shown:?} lacks {expect:?}"
        );
        assert!(shown.starts_with("plugin.toml"), "{shown}");
        assert!(!shown.contains('\n'), "{shown:?}");
        assert!(shown.len() < 600, "{shown:?}");
    }
}

#[test]
fn syntax_errors_name_the_line() {
    let e = parse("id = \"demo\nname = 1\n").unwrap_err();
    assert!(e.at.starts_with("line 1"), "{e}");
}

#[test]
fn every_file_of_a_manifest_is_listed_once_sorted() {
    let m = parse(&std::fs::read_to_string(dir("good").join("full.toml")).unwrap()).unwrap();
    assert_eq!(
        m.files(),
        [
            "icon.png",
            "l10n/de.ftl",
            "l10n/en.ftl",
            "l10n/pt-br.ftl",
            "plugin.wasm"
        ]
    );
    let m = parse(&std::fs::read_to_string(dir("good").join("lua.toml")).unwrap()).unwrap();
    assert_eq!(m.files(), ["format.lua", "main.lua", "util.lua"]);
}

#[test]
fn size_and_shape_limits() {
    let base = std::fs::read_to_string(dir("good").join("minimal.toml")).unwrap();
    // Larger than the limit: refused before it is parsed.
    let big = format!("{base}# {}\n", "x".repeat(MAX_MANIFEST));
    assert!(parse(&big)
        .unwrap_err()
        .message
        .contains("larger than 64 KiB"));
    // Deep nesting of arrays and inline tables: an error, not a stack overflow.
    for deep in [
        format!("{base}x = {}{}\n", "[".repeat(5000), "]".repeat(5000)),
        format!("{base}x = {}1{}\n", "{a=".repeat(2000), "}".repeat(2000)),
    ] {
        assert!(parse(&deep).is_err());
    }
    // Too many rights, dock ids and settings.
    let rights: String = (0..49)
        .map(|i| format!("[[rights]]\nid = \"events.k{i}\"\nwhy = \"x\"\n"))
        .collect();
    assert!(parse(&format!("{base}{rights}"))
        .unwrap_err()
        .message
        .contains("more than 48"));
    let ids: Vec<String> = (0..65).map(|i| format!("\"c{i}\"")).collect();
    let docks = format!(
        "{base}[[rights]]\nid = \"dock.command\"\nwhy = \"x\"\n[docks]\ncommand = [{}]\n",
        ids.join(",")
    );
    assert!(parse(&docks).unwrap_err().message.contains("more than 64"));
}

#[test]
fn control_characters_in_every_text_are_refused() {
    let base = std::fs::read_to_string(dir("good").join("minimal.toml")).unwrap();
    for bad in [
        "\\u0000", "\\u001b", "\\u200b", "\\u2066", "\\ufeff", "\\u0085", "\\u2028",
    ] {
        for key in ["name", "description", "license"] {
            let text = base.replacen(&format!("{key} = \""), &format!("{key} = \"a{bad}"), 1);
            assert!(parse(&text).is_err(), "{key} {bad}");
        }
    }
}

#[test]
fn rights_known_to_the_manifest_are_the_rights_of_the_host_interfaces() {
    // Every right opens an interface of the host, and every interface has a right.
    use patina_ids::Right;
    use patina_plugin_host::Iface;
    for r in RIGHTS {
        assert!(Iface::of_right(&Right((*r).to_owned())).is_some(), "{r}");
    }
    // `env` (time, time zone, language) needs no right: it is read-only and tells nothing a
    // plugin could not know.
    for i in Iface::ALL.into_iter().filter(|i| *i != Iface::Env) {
        assert!(
            RIGHTS
                .iter()
                .any(|r| *r == i.family() || r.starts_with(&format!("{}.", i.family()))),
            "{i:?}"
        );
    }
    assert!(right_known("events.pane-opened") && right_known("events.publish"));
    assert!(!right_known("events.") && !right_known("events.A") && !right_known("dock.*"));
}

#[test]
fn the_api_line_says_the_minor_version_a_plugin_needs() {
    let base = std::fs::read_to_string(dir("good").join("minimal.toml")).unwrap();
    let with = |api: &str| base.replace("api = 7", &format!("api = {api}"));
    assert_eq!(parse(&with("7")).unwrap().api_minor, 0);
    assert_eq!(parse(&with("\"7.1\"")).unwrap().api_minor, 1);
    for bad in [
        "\"7.0\"",
        "\"7.2\"",
        "\"7.1.0\"",
        "\"7.\"",
        "\"7.-1\"",
        "\"7.+1\"",
        "\" 7.1\"",
        "7.1",
        "true",
        "[7]",
    ] {
        assert!(parse(&with(bad)).is_err(), "{bad}");
    }
}

#[test]
fn every_right_of_api_71_needs_the_api_line_that_says_so() {
    for right in RIGHTS_71 {
        assert!(right_known(right), "{right}");
        assert!(RIGHTS.contains(right), "{right}");
    }
    // The 7.0 rights are exactly the ones before 7.1.
    assert_eq!(RIGHTS.len() - RIGHTS_71.len(), 27);
}
