# Security policy

Patina is a hobby project, licensed under GPL-3.0-or-later and provided as is,
without any warranty (see `LICENSE`). There is no security guarantee. The
measures below lower the risk; they do not rule out bugs.

## Supported versions

Only the latest release gets fixes. Please update before reporting.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub: open the
[Security tab](https://github.com/chrweiss123/patina/security) of the repository
and click **Report a vulnerability**. Do not open a public issue for a
vulnerability.

Helpful: the Patina version (`patina --version`), the distribution, the steps to
reproduce and what an attacker could achieve. Leave out any secrets.

What to expect: reports are handled on a best-effort basis, as time allows.
The answer comes in the private advisory; fixes go into a new release and are
noted in the changelog.

## Checks that run

CI runs on every push to `main`, every pull request and every release tag:

- The test suite (`cargo test`).
- `cargo clippy` and `cargo fmt --check`; findings fail the run.
- `cargo deny` (licences, sources, duplicate crates, known vulnerabilities,
  unsound and unmaintained crates; configuration and exceptions with reasons in
  `deny.toml`) and `cargo audit`. Both also run once a week, so new advisories
  show up without a code change.
- Fuzzing of the parsers (terminal input, configuration and state files,
  colour schemes, shortcuts): briefly on every run, longer in the weekly run.
- The actions used in CI are pinned by commit hash. Downloaded helper tools
  (cargo-deny, cargo-audit, appimagetool) are pinned by version and checked
  against a SHA-256 checksum; the Rust toolchains (stable and the nightly used
  for fuzzing) are pinned by version and installed with rustup, cargo-fuzz by
  version from crates.io.
- A release is only published when all of these checks pass, and only after a
  manual approval.

See also the [Security](README.md#security) section of the README for how
Patina handles links, the clipboard, files and the network.

## Signed releases

Release packages are built by CI from the tagged commit. Publishing needs a
manual approval; only that job has access to the signing key. Every file is
signed with [minisign](https://jedisct1.github.io/minisign/) (key ID
`E203A5586A4A0364`), and each signature is checked against the public key built
into Patina (`assets/minisign.pub`) before the release is created. Verify a
download with:

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

The built-in updater installs only packages that carry a valid signature from
this key.
