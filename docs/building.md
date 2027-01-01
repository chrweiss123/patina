# Building

Requires Rust 1.90 or newer (`rust-version` in `Cargo.toml`; CI builds with
1.93) and a C compiler (for AWS-LC, the crypto of TLS, and `ring` in the
pane VPN). Graphics and window libraries are only loaded at runtime. Distributions often ship an older Rust (Debian 13: 1.85,
Ubuntu 24.04: 1.75), so install it with [rustup](https://rustup.rs) (or your
distribution's `rustup` package):

```bash
sudo apt install gcc curl
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo build --release
cargo run --release
```

On slow machines, `cargo build -j 2` limits the load. The shell from `$SHELL`
is started.

Tests: `cargo nextest run` ([cargo-nextest](https://nexte.st), every test in a process
of its own, in parallel; `.config/nextest.toml`), or `cargo test -- --test-threads=1`. The
stress tests in `src/stress` (the
whole app without a window, fed with large and hostile output, many tabs,
windows, images and plugins; they fail on leaks, panics and time limits) are
skipped there; CI runs them with
`cargo test --profile stress stress:: -- --ignored --test-threads=1`.
`PATINA_STRESS_SCALE=0.05` makes them small enough for a debug build.
`ci/perf.py` compares the start time, idle CPU, output speed and memory of
Patina binaries in a headless sway (`python3 ci/perf.py --binary
branch=target/release/patina --binary old=/usr/bin/patina --gate old`; it uses
only temporary folders). The CI job "Coverage" runs the tests with
`cargo llvm-cov` and lists the coverage of the critical files against their
floors in `.github/coverage-floors.txt`.

## Before a push

`scripts/ci-local.sh` runs the fast checks of CI on your machine: formatting, clippy, the
tests of the CI scripts, the tests in English and in German (cargo-nextest, with a temporary
home folder),
the fuzz targets over their seeds and, when the documentation changed, the two books without
warnings. Run it before every push and push only when it ends with "all green". It runs
every test once: CI runs a failed test a second time and marks one that passes then as a
warning ("Flaky test"), so a test that fails here but passes in CI still needs a look.
`--full` adds the documentation, cargo-deny, cargo-audit and the example plugins.

`scripts/gui-headless.sh BINARY [OLD_VAULT PASSWORD]` starts a (debug) binary under Xvfb with
software drawing, clicks through the start, the close, and, given a vault of 3.0, the question
"Take over the vault?" (wrong password, takeover, lock, unlock), checks the files and keeps
screenshots in `./gui-shots`. It needs Xvfb, xdotool and ImageMagick, best in a throwaway
container; it uses temporary folders only.

CI runs in stages (`.github/workflows/`):

- every push to a work branch: `checks.yml`, the same fast checks (`docs.yml` when the
  documentation changed; the documentation alone does not run `checks.yml`, except
  `CHANGELOG.md` and the pages built into the binary); by hand
  `gh workflow run checks.yml --ref <branch>`;
- pull requests to `main` and `release/*`, `main` itself and `v*` tags: `ci.yml`, the full run with the
  packages, smoke tests, stress, conformance, coverage, performance and fuzzing. By hand:
  `gh workflow run ci.yml --ref <branch>` (`-f quick=true` only the fast checks and the
  dependencies, `-f extra='perf soak'` adds groups, `-f release_dry_run=true` everything a
  tag runs plus the release job without signing or publishing);
- every night: `nightly.yml`, the full run with every smoke image, the upgrades from the oldest release still in the repositories and the previous one,
  the three-hour soak test and longer fuzzing;
- signing and publishing: `release.yml`, called by `ci.yml` for a tag.
