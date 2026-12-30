# Security review of 3.0 (first review)

This is the first independent review of the 3.0 rebuild. The reviewer did not write the code and
worked against it: every area was read, and wherever a defence could be tested, an attack test
was written that fails when the defence is missing. The tests stay in the test suite as
regression tests. This page lists what was looked at, what was found, what was fixed and what is
left.

## Scope

1. The rights engine (`patina-rights`) and the app side of it (`rights_app`, `rights_gate`,
   `rights_store`, the policy).
2. The plugin host (WebAssembly and Lua), the plugin store, the package format, signatures and
   the network function.
3. The Lua sandbox.
4. The dock points: marks, hover cards, panes, bars, menus, settings pages, data channels,
   events, command names and shortcuts.
5. Modules and `modules.toml`.
6. The new file formats and readers: `inventory.json`, `rights.toml`, `settings.toml`, layout
   pages in `session.json`, bars and modules files, the file preview readers, the `ssh_config`
   `Include` walk.
7. The cryptography that 3.0 touches: the hybrid signature (Ed25519 and ML-DSA-87), key handling
   and the trust-on-first-use key store.

## Method

- Reading of the code against the claims in `rights.md`, `policy.md`, `modules.md` and the
  plugin security page: each sentence that says "never" or "always" was turned into an attack.
- Attack tests with hostile input: patterns, case and Unicode tricks in resources, grants that
  outlive their plugin, replayed one-use answers, hostile files, plugins built in the tests from
  source (WebAssembly text and Lua text) that try every import, loop, allocate or hold the worker.
- Questions asked for each dock point: which right does it need, who draws what the user sees,
  what does it cost when a plugin makes it as large as the limits allow.
- No real network and no real `ssh` in any test.

## Findings

Severity is the reviewer's view of the damage if the weakness were used, not of how likely it is.

| # | Severity | Where | Status |
|---|----------|-------|--------|
| F1 | Medium | `never` rule for a name did not forbid the name with a port | fixed |
| F2 | Medium | events and other checks used the consent only, not the engine | fixed |
| F3 | Medium | `pane.send` could type a single line without showing it | fixed |
| F4 | Low | the memories of one WebAssembly call had no common limit | fixed |
| F5 | Low (availability) | one plugin could hold the shared worker for nearly all the time | fixed |
| F6 | Low | grants of a plugin folder deleted outside Patina stayed in `rights.toml` | fixed |
| F7 | Low | compiling a component could hold the shared worker, uninterruptibly | fixed |
| F8 | Low | a Markdown image path with `..` or through a linked folder left the document's folder | fixed |
| F9 | Low | a one-use grant without a resource answered a question about any resource | fixed |
| F10 | Low | events showed host names, folders and rule text in clear in presentation mode | fixed |

**F1, a `never` entry without a port.** `never = ["net.fetch=evil.example"]` compared the entry
with the resource `evil.example:443` as a whole and did not match, so the one resource the policy
forbids was open. Fix: a `never` entry for a name without a port forbids the name with every
port (`forbidden_matches` in `patina-rights`). `only` stays exact, port included, because a list
of allowed targets must not grow by itself. Tests: `a_forbidden_name_stays_forbidden_with_a_port`
and `crates/patina-rights/tests/attacks.rs`.

**F2, checks that looked at the consent only.** Delivering events to a plugin, the right to read
a pane for the `command` and `values` of a rule event, the `{match}` argument of a hover card,
the filter of the command registry and the check before a command runs asked "did the user
approve this plugin at install time" and not "does the engine allow it now". A policy `deny` or
`ceiling`, or a revoke on the Rights page, therefore did not stop a plugin from receiving pane
or host events, contrary to the statement that every call is checked again. Fix: the gate
answers with the consent and the engine (`Engine::permits`, a decision that asks nothing and
writes no log line). Test:
`what_is_delivered_without_a_call_stops_when_the_policy_or_the_user_says_so`.

**F3, `pane.send` and the text.** The one-use answer to a `pane.send` question named the pane and
not the text. For a single line sent to a pane without a live program, Patina typed the text
without showing it. Fix: every text a plugin sends goes to the user whole, in the card of the
password guard with the plugin named, before anything is typed. Test:
`text_a_plugin_sends_always_waits_for_the_user_with_the_whole_text`.

**F4, WebAssembly memories.** The limit applied to each memory, so a component with eight
memories could take eight times the budget. Fix: the memories of one call share one budget. Test:
`several_memories_share_one_memory_budget`.

**F5, the worker.** All plugins share one worker thread. A plugin that always used just under
the time limit of a call was never counted as failing, and every other plugin waited behind it.
Fix: the time a plugin held the worker is added up; more than 15 of the last 30 seconds stops the
plugin with a reason that the user sees. Tests:
`a_timed_call_tells_how_long_the_plugin_ran_and_not_how_long_it_waited` and
`a_plugin_that_holds_the_worker_for_half_the_time_is_stopped`.

**F6, grants of a vanished plugin.** Grants are dropped when a plugin is removed or switched off
in Patina. A folder deleted by hand left `Always` grants in `rights.toml`, and a new plugin with
the same id (ids are free to take) would have started with them. Fix: after every complete
listing of the installed plugins, the stored grants of plugins that are not installed are
dropped. A listing with problems does not drop anything. Test:
`the_grants_of_a_plugin_whose_folder_is_gone_do_not_wait_for_the_next_plugin_of_that_name`.

**F7, compile time.** A component of up to 16 MiB was compiled on the worker, and a compile
cannot be interrupted, so a component made to compile for a very long time stopped every other
plugin. Fix: the compile runs on a helper thread of its own with a wall-clock limit of 60
seconds; past it the plugin is refused with a clear reason, and the worker is never involved.
Compiles within their limit run side by side (Patina starts all enabled plugins at once); while one that ran past the limit still runs, no new one starts, so a hostile package cannot pile up threads. The offline check (`patina --plugin-tool verify`) and the install review use the same bounded compile. Tests:
`a_compile_that_takes_too_long_is_refused_and_never_holds_the_worker` and
`a_compile_that_panics_frees_the_next_one`, `the_offline_check_ends_by_the_same_time_limit_and_nothing_starts_while_one_is_stuck` and `plugins_that_load_at_the_same_time_are_all_compiled`.

*The value of the limit.* The first value, 30 seconds, refused the official JavaScript example
(a 13 MiB component: the JavaScript engine is in it): measured, one fast core of a release build
needs 19 seconds for it, a slower machine more, and a debug build of the compiler seven minutes.
A limit that refuses what the project ships is wrong for a user's slow machine, and what it must
stop is a component made to compile for minutes, which 60 seconds still does (the compile work
is bounded by the 16 MiB size limit, so an abandoned compile ends by itself). Two measures made
the real compile shorter, so the limit has room: the compile runs on all cores (wasmtime's
`parallel-compilation`; the same total work, so a hostile component takes the cores for a
shorter time, not longer; 13 MiB: 19 s on one core, about 5 s on four), and the tests build the
compiler (Cranelift) optimised (`[profile.dev.package.*]` in Cargo.toml). Test:
`a_component_of_the_size_of_a_script_engine_loads_within_the_compile_limit` (3 MiB of
generated functions; it fails with the old settings: 35 s against 30 s). Considered and not
done: a cache of the compiled code on disk (loading it is `unsafe` in wasmtime and runs native
code, so a changed file would run outside the sandbox; the data directory is not a trust
boundary worth that), and the Winch baseline compiler (its code is slower on every call, and
Cranelift is the backend that wasmtime tests and fuzzes most).

**F8, Markdown images.** The check let `../x.png` through, and a folder that is a link to
somewhere else led out of the document's folder (only a PNG is shown, but the file is not the
document's). Fix: a path with a `..` part is not an image path, and on the local disk the path
must still be inside the folder of the document after every link on the way is resolved. A document on a remote host shows no images at all, because Patina cannot see the links on the way there. Tests:
`local` in the Markdown tests and `an_image_never_comes_from_outside_the_folder_of_the_document` and `no_image_is_ever_read_from_a_remote_host`.

**F9, one-use grants.** A grant of one use that has no resource answered any resource of that
subject and right. The app only makes such grants with the resource it asked about, so no path
used it, but the engine no longer relies on that: a one-use grant answers exactly the resource it
names (or none). Test: `a_once_answer_without_a_resource_is_not_a_pass_for_every_resource`.

**F10, presentation mode and events.** A plugin with `events.host` or `events.pane` got host
names and folders in clear, and rule events carried the matched text, although the presentation
mode masks the same names on the screen. Fix: while the mode is on, the host, the folder and the
data text of every event are masked before the plugin gets them. No new right: a plugin that
needs the real names has the mode switched off. Test:
`the_names_in_an_event_are_masked_while_the_presentation_mode_is_on`.

## Checked without a finding

- **Rights engine.** Strictest wins in every order of `deny`, `ceiling`, `lock`, `only`, `never`
  and grants; case and Unicode in right names (unknown right, refused); `Once` is used up by the
  first request and does not match another resource; a grant for one subject kind does not leak to
  another (a Lua script does not use the grants of its WebAssembly plugin); rights the catalogue
  does not allow to be granted are skipped when `rights.toml` is read; the clock never runs
  backwards; the log keeps neither the reason nor the text of a command. The question queue is
  bounded (32, four per subject), answers that allow count only 600 ms after the card came up
  and again after the window got the focus.
- **`rights.toml`.** Size and record limits, atomic write with mode 600, a broken file is set
  aside as `.broken`, a hostile file gives no more than the defaults.
- **Plugin ids and names.** Ids are `[a-z0-9-]`, so `plugin.<id>.<name>` cannot be spelled by
  another plugin. A plugin never takes a shortcut that is in use.
- **Network function.** Only names the user approved, https only, no IP literal, no redirect
  followed, a header allow-list, secrets added by Patina and removed from the answer. Because the
  certificate must match the approved name, a name that resolves to an inner address gets no
  answer from a server without that certificate.
- **Packages.** Archive reader (traversal, links, duplicates, sizes and counts), hybrid signature
  (both signatures must verify, no downgrade), trust on first use, repository rollback and index
  tampering, the install in two renames, the consent file. Plugins of API 1 to 6 are refused with
  a text that says what to do.
- **Lua.** The existing suite was read and extended: an error value or a table with metamethods
  (`__tostring`, `__index`, `__len`, `__pairs`) that loops when the host reads it is stopped by
  the instruction limit.
- **Dock points.** Each point has its own right. Plugin texts are drawn by Patina in its own
  frame with the plugin named. The scan for marks is bounded (256 rows per frame, 1024 columns, 64
  rules, 32 marks per row) and the pattern is a subset a linear engine compiles. Settings with a
  secret are not returned by `setting_get`. Secrets are bound to the plugin that stored them.
- **Modules.** A switched-off module stops its work and its listeners; `modules.toml` is bounded
  (64 KiB, 512 entries) and where an entry is repeated the stricter one wins.
- **Readers.** `ssh_config` `Include` (real path under the home folder or `/etc/ssh`, no links,
  1 MiB per file, 256 files, depth 16, loops found), the preview reader (regular files only, no
  `/proc`, bounded reads), settings files, layout pages (nodes, depth, pages, state bytes).
- **Cryptography.** Both signatures of the hybrid scheme cover the same composite message;
  secret key material is zeroed on drop; no comparison of secrets with `==`.

## Residual risks

- **The user clicks "allow".** A plugin that asks for `net.fetch` to a name and `pane.read`
  can send what it reads to that name. The policy keys `only` and `never` close that for
  organisations; for a person the card is the defence.
