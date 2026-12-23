# Security policy

Patina is a hobby project, licensed under GPL-3.0-or-later and provided as is,
without any warranty (see `LICENSE`). There is no security guarantee. The
measures below lower the risk; they do not rule out bugs.

The plugin SDK and the example plugins in `examples/plugins` are licensed under
`MIT OR Apache-2.0`, also without any warranty. A plugin is not covered by
Patina's licence or by this policy: Patina's protections against a plugin
(described under "Plugins" below) do not depend on how the plugin is licensed
or built.

## Supported versions

| Version | Supported |
|---------|-----------|
| 0.8.x   | yes       |
| < 0.8   | no        |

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

## Plugins

Plugins (see [Plugins](README.md#plugins)) are the largest attack surface
Patina has: code from someone else that runs inside it. They are kept small:

- **Sandbox.** A plugin is a WebAssembly module run by Wasmtime 36 (LTS). It
  gets no imports at all: no WASI, so no files, network, programs, clock or
  randomness. Every call runs in a fresh instance, so nothing (such as screen
  text) carries over to a later call. A call gets 32 MiB of memory, a fuel
  budget of 5·10⁸ and a wall-clock limit of 2 seconds (epoch interruption, so
  a loop of cheap but slow operations is stopped too). Input and output are
  bounded, the answer is strict JSON, traps and panics are errors. All plugins
  share one worker thread with a queue of 64 calls, started only when a plugin
  is enabled. A plugin that fails three times in a row (its own traps, invalid
  answers or time-outs) is suspended; a call that only waited behind another
  plugin and never ran counts against nobody.
- **Rights.** A plugin asks for rights in its manifest; you grant them one by
  one at install and can revoke each at any time. `screen.read` (the active
  pane's screen, only when you run one of its commands) and `pane.send` start
  off; a plugin with both is marked as **powerful** everywhere. `network`,
  `files` and `programs` are known but always refused. Rights are checked at
  every action.
- **Text into panes.** A send is at most 4 KiB, holds no control characters
  other than tab and line feed and nothing that hides or reorders text, and is
  limited to 5 per 10 seconds (status hints to one per second). Text for a
  live pane or several panes (broadcast) always goes through a confirmation
  that shows the whole text, control characters made visible, and says
  whether Enter is pressed after it. Snippets from plugins never press Enter
  by themselves.
- **Archive.** A `.patina-plugin` file is a strict tar subset: fixed member
  names, no paths, links or extensions, checked sizes and checksums (at most
  8 MiB, the module 4 MiB, the manifest 64 KiB). It is installed into
  `$XDG_DATA_HOME/patina/plugins/<name>/` (folders 700, files 600, written
  atomically, never through links).
- **Signatures.** Plugins can be signed with minisign. The key is remembered
  at the first install (trust on first use) and checked again on every load;
  the module's signature is bound to the manifest's, so parts of different
  versions do not verify together. Unsigned plugins and plugins whose key
  changed are shown in a warning box and can only be installed after ticking
  "I trust this plugin" / "I trust the new key". The key stays remembered
  after a plugin is removed, so an unsigned file of the same name later gets
  the step-down warning.
- **Action log.** Every plugin action is logged with time, plugin, right, pane
  and outcome in `plugins.log` (state folder, rotated), never with its content.
- **Off switches.** `patina --no-plugins` or `PATINA_NO_PLUGINS=1` start a
  separate Patina without any plugin; `[plugins] enabled = false` switches all
  of them off. `patina --check-plugin <file>` checks a file and calls it once
  without installing it or touching the installed plugins.

## Other protections

See also the [Security](README.md#security) section of the README.

- **One Patina per session.** The running Patina listens on a socket in
  `$XDG_RUNTIME_DIR/patina/` (folder 700, socket 600; never in `/tmp`). Both
  ends check that the other runs as the same user (`SO_PEERCRED`). The
  protocol is a few strictly checked lines that can only ask for a new window
  or the dropdown window, with a start folder and an activation token; never a
  program, arguments or variables. `patina --toggle` always uses the socket.
- **Images.** kitty graphics and Sixel are decoded on a thread of their own
  per pane within fixed limits (4096 × 4096 pixels, 64 MiB per transfer,
  128 MiB per pane, 320 MiB in total), only from data in the output: files,
  temporary files and shared memory are refused. Images are off in ssh panes
  (and under tmux, screen and similar programs) unless you turn them on.
  Answers to programs are fixed texts with numbers.
- **Paste.** Pasted text loses C0 control characters except tab, line feed
  and carriage return, DEL and C1 control characters, with or without
  bracketed paste.
- **Links.** Only `http` and `https`, opened without a shell. A link whose
  text pretends another host, or whose text is too long or cut to be checked,
  asks first. Clickable host names only fill in the quick connect.
- **Signals.** SIGTERM and SIGHUP end Patina cleanly (session saved,
  recordings finished). A repeat within 2 seconds is part of the same burst
  (systemd sends SIGHUP right after SIGTERM); a later one ends a hanging
  Patina at once.
- **Recordings.** The folder must be a real folder of yours (no symbolic link,
  not another user's) and is set to 700 if others have rights on it; files are
  created with `O_NOFOLLOW`, mode 600, and never overwrite an existing name.
  `keep_days` deletes only regular files with a recording's name.
- **Updates.** The updater installs only packages with a valid signature from
  the release key, bound to the release. It runs `pkexec`, `apt`, `dnf`,
  `rpm`, `dpkg` and `pacman` by absolute path. The Arch package is checked
  with minisign by Patina, not with a pacman key, before `pkexec pacman -U`.
- **Network.** The update check is Patina's only network connection. OSC 52
  (clipboard access by programs) is disabled.

## Known limits

- Any program in a pane can write shell integration marks (OSC 133). They only
  drive command blocks, local notifications, "copy without prompts" and block
  times; panes of live hosts stay red, and remote panes never notify.
- The live host warning while typing directly into a pane is best effort; the
  broadcast input line is checked reliably.
- While a program uses the mouse, Ctrl+click on links and hosts goes to the
  program; Ctrl+Shift+click opens them.
- The link check also asks for harmless link texts that look like a host name
  (`README.md`); hosts with non-ASCII letters always ask.
- The shell integration is left out when `~/.local/state` is writable by the
  group or others.
- The deny list for profile variables is a guard rail against mistakes, not a
  security boundary: the config file is yours.
- Recordings, profiles and snippets are plain text: keep secrets out of them.
- GitHub turns off the weekly scheduled CI run after 60 days without activity
  in the repository; new advisories then only show up with the next change.

## Checks that run

CI runs on every push to `main`, every pull request and every release tag:

- The test suite (`cargo test`), with zsh and fish installed for the shell
  integration tests.
- Stress tests: the whole app without a window, fed with large and hostile
  output, many tabs, windows, images and plugins (including an endless and a
  memory-hungry module); they fail on leaks, panics and time limits.
- `cargo clippy` and `cargo fmt --check` (also of the fuzz crate); findings
  fail the run.
- `cargo deny` (licences, sources, duplicate crates, known vulnerabilities,
  unsound and unmaintained crates; configuration and exceptions with reasons in
  `deny.toml`) and `cargo audit`. Both also run once a week, so new advisories
  show up without a code change. The plugin SDK and examples are checked with
  their own `examples/plugins/deny.toml`, which allows only permissive
  licences.
- Fuzzing of the parsers (terminal input including images, configuration and
  state files, colour schemes, shortcuts, the link check, the prompt
  detection, the instance socket's requests, the plugin archive, manifest and
  answers, the performance meter's `/proc` and `/sys` readers, the text tools):
  briefly on every run, longer in the weekly run.
- The example plugins and their SDK are linted, tested, built for WebAssembly,
  packed (signed and unsigned) and checked with `patina --check-plugin`.
- A performance comparison with earlier releases (their downloads are checked
  against their signatures first) and a coverage report. Both are
  informational and do not block a release.
- The actions used in CI are pinned by commit hash and the build containers by
  digest. Downloaded helper tools (cargo-deny, cargo-audit, cargo-llvm-cov,
  rustup-init, appimagetool) are pinned by version and checked against a
  SHA-256 checksum; the Rust toolchains (stable and the nightly used for
  fuzzing) are pinned by version and installed with rustup, cargo-fuzz by
  version from crates.io. Tag builds use no cache.
- A release is only published when the tests, stress tests, lint, dependency
  checks, fuzzing, packages, smoke tests and plugin examples pass, and only
  after a manual approval.

## Signed releases

Release packages are built by CI from the tagged commit. Publishing needs a
manual approval; only that job has access to the signing key. Every file is
signed with [minisign](https://jedisct1.github.io/minisign/) (key ID
`E203A5586A4A0364`), and each signature is checked against the public key built
into Patina (`assets/minisign.pub`) before the release is created. After
publishing, the same job puts version and SHA-256 checksum of the signed tarball
into the AUR `PKGBUILD` (`packaging/arch/`) with one commit on `main` under the
bot identity; that commit may change only `pkgver`, `pkgrel` and `sha256sums`,
and the job has no rights beyond `contents: write`. Verify a download with:

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

The built-in updater installs only packages that carry a valid signature from
this key.
