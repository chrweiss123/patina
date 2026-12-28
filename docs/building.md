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

Tests: `cargo test -- --test-threads=1`. The stress tests in `src/stress` (the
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
