// SPDX-License-Identifier: GPL-3.0-or-later
//! Character widths: `ci/conformance/widths.py` prints samples in the pane and asks where the
//! cursor went; the advance must be glibc's `wcswidth` (what bash, readline, vim and most
//! programs use to place the cursor). The core takes widths per code point from
//! unicode-width; where its Unicode version differs from glibc's, the difference is a
//! documented deviation (case: the sample's name).

use super::{have, repo_file, Checks, Conf};

#[test]
#[ignore = "conformance test: CI job `conformance` (cargo test --profile stress -- --ignored conformance::)"]
fn character_widths_match_glibc() {
    if !have("widths", "all", &["python3"]) {
        return;
    }
    let mut conf = Conf::new("conformance-widths");
    let mut checks = Checks::new("widths");
    let out = conf.h.dir().join("widths.jsonl");
    let script = repo_file("ci/conformance/widths.py");
    conf.run(&format!(
        "python3 -I '{}' '{}'",
        script.display(),
        out.display()
    ))
    .expect("widths.py ran");
    let text = std::fs::read_to_string(&out).expect("widths.py wrote its results");
    let mut samples = 0;
    for line in text.lines() {
        let result: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
        let name = result["name"].as_str().unwrap_or("?");
        let code_points = result["text"].as_str().unwrap_or("?");
        let advance = result["advance"].as_i64();
        let glibc = result["wcwidth"].as_i64();
        let outcome = match (advance, glibc) {
            (Some(advance), Some(glibc)) if advance == glibc => Ok(()),
            (Some(advance), Some(glibc)) => Err(format!(
                "{code_points}: the cursor advanced {advance}, glibc's wcswidth says {glibc}"
            )),
            _ => Err(format!("{code_points}: no cursor position reported")),
        };
        checks.record(name, outcome);
        samples += 1;
    }
    checks.record(
        "samples",
        if samples >= 20 {
            Ok(())
        } else {
            Err(format!("only {samples} samples came back"))
        },
    );
    checks.finish();
}
