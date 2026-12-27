# Security checklist for authors

Patina contains what a plugin can do, but users trust you with what you ask for. Go through
this list before every release.

## Rights

- [ ] Ask only for the rights the plugin needs today. Every right is a switch the user has to
      understand.
- [ ] Avoid **powerful** combinations (`screen.read` with `pane.send` or `network`) unless the
      plugin is pointless without them. Say in the description why you need them.
- [ ] The plugin still answers sensibly when a right is switched off (a hint instead of a
      failure).
- [ ] `[network]` lists only the servers you really contact; no "just in case" entries.
- [ ] With `pane.git` and `network`, say in the description where the repository path and the
      branch go; send them only to the server that needs them.

## Input

- [ ] Treat everything in a request as untrusted: screen text, selections, channel data from
      other plugins, server responses, even settings values.
- [ ] Parse JSON defensively: missing members, wrong types, huge arrays. Never `unwrap()` on
      data from outside; a panic is a failure, and three suspend the plugin.
- [ ] Ignore unknown request members and answer unknown calls with `{}`.

## Output

- [ ] Clean text before you send it to a pane (`sendable()` in the SDK).
- [ ] Never press Enter (`enter: true`) unless the user asked for exactly that command. Prefer
      letting the user review the line.
- [ ] Never build shell commands from screen text or server data. If you must, quote every value
      and keep the command fixed.
- [ ] Rule suggestions: clear names, a description that says what happens, `suggest` rather
      than `run`.
- [ ] Error messages and hints contain no secrets and no response bodies.

## Network and secrets

- [ ] Use `"secret": true` / `secret_named()`; never ask the user to put a token into a text
      settings field.
- [ ] Limit each token to the servers that need it (`hosts` in `[secret]` or the secret field).
- [ ] Handle every `error` of a response (`secret-missing`, `secret-locked`, `timeout`, …).
- [ ] Do not follow redirects blindly: a `location` may point anywhere. Only request servers of
      your manifest.
- [ ] Stay well within the rate limit (10 requests a minute); prefer a `refresh_interval` of a
      minute or more.
- [ ] Publish only what readers need in channels; never tokens or raw responses.

## Settings

- [ ] Give each field a `pattern`, `max_length` or `min`/`max`, so Patina refuses bad values
      before your plugin sees them.
- [ ] Still check values in the plugin and fall back to the default.
- [ ] Keep keys stable across versions; add new keys instead of changing meanings.

## Release

- [ ] Sign the plugin; keep the secret key and its password out of the repository and the CI
      logs.
- [ ] Use plain `X.Y.Z` versions and raise the version for every release.
- [ ] `cargo test`, `cargo clippy -- -D warnings` and `patina --check-plugin` pass; the report
      shows exactly the rights, servers and token you expect.
- [ ] Check your dependencies (for example with `cargo deny` or `cargo audit`); every crate you
      add runs inside your users' terminal.
- [ ] For a repository: `patina --plugin-tool verify` passes, and the key line is published on
      a channel users trust.
- [ ] The description says what the plugin does, which servers it contacts and what it sends
      there.

## If something goes wrong

- [ ] A security problem in your plugin: publish a fixed version quickly, and tell users what
      was affected.
- [ ] A lost or leaked signing key: make a new one, publish the new key on a trusted channel and
      explain why users see a key warning.
- [ ] A security problem in Patina itself: report it as described in Patina's
      [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md).
