# Security review of 3.0

This page has two parts: the first review (F1 to F10) and the second
review (the entries A, B, W and R), made later by a different reviewer who attacked the whole as an
outsider, including the CI and release workflows and the runner of the build machine.

## First review

This is the first independent review of the 3.0 rebuild. The reviewer did not write the code and
worked against it: every area was read, and wherever a defence could be tested, an attack test
was written that fails when the defence is missing. The tests stay in the test suite as
regression tests. This page lists what was looked at, what was found, what was fixed and what is
left.

### Scope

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

### Method

- Reading of the code against the claims in `rights.md`, `policy.md`, `modules.md` and the
  plugin security page: each sentence that says "never" or "always" was turned into an attack.
- Attack tests with hostile input: patterns, case and Unicode tricks in resources, grants that
  outlive their plugin, replayed one-use answers, hostile files, plugins built in the tests from
  source (WebAssembly text and Lua text) that try every import, loop, allocate or hold the worker.
- Questions asked for each dock point: which right does it need, who draws what the user sees,
  what does it cost when a plugin makes it as large as the limits allow.
- No real network and no real `ssh` in any test.

### Findings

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

### Checked without a finding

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

### Residual risks

- **The user clicks "allow".** A plugin that asks for `net.fetch` to a name and `pane.read`
  can send what it reads to that name. The policy keys `only` and `never` close that for
  organisations; for a person the card is the defence.

## Second review

The second review did not read the first one's conclusions as given: every area was attacked
again with new tests (plugin packages and hostile components, the first start with
interrupted runs, every file and message parser with inputs made to be slow or deeply
nested, the workflows and the runner's scripts). The tests stay as regression tests. Test
attacks ran only against fixtures made in the tests: no real network, host or runner.

### Scope

Everything of the first review, and in addition: the first start (`first_start.rs`), the updater,
the AI provider code, the relay and share messages, secrets and presentation mode in logs and
errors, the pane types of plugins with embedded terminals, the package install paths, the
workflows (`ci.yml`, `checks.yml`, `release.yml`, `docs.yml`, `nightly.yml`) and the self-hosted
runner (`ci/runner/`).

### Findings

| # | Severity | Where | Status |
|---|----------|-------|--------|
| A1 | Medium (availability) | one plugin call could queue millions of requests to the interface | fixed |
| A2 | Low/Medium | a plugin could name itself like Patina or another plugin | fixed |
| A3 | Low/Medium | a hover card did not name its plugin | fixed |
| A4 | Medium | an unsigned or re-keyed package kept the consent of the earlier one | fixed |
| A5 | Low/Medium | a new plugin inherited the data and the saved token of an earlier one of its id | fixed |
| A6 | Low/Medium (availability) | all enabled plugins compiled at once | fixed |
| B1 | Low (data loss) | a first start cut off halfway set the new 3.0 folders aside at the next start | fixed |
| W1 | Low/Medium | a tag on a commit outside `main` was signed and published as a release before any check | fixed |
| R1 | Medium (CI) | what a job of the self-hosted runner left behind survived the hooks | fixed |
| R2 | Medium (CI) | a job could change the runner it runs on and so the result of later runs, a tag run included | fixed for releases, see the residual risk |

**A1, requests to the interface.** Toasts, clipboard copies, custom events, refreshes,
subscriptions and settings went through an unbounded queue, and a changed setting wrote the
settings file every time. A Lua loop queued far more than the 256 requests the interface takes
per tick. Fix: sliding limits for each plugin (toasts and clipboard copies: 10 per 10 seconds;
events, refreshes, subscriptions and changed settings: 200 per 10 seconds); a refused call is
answered with `Unavailable`. Test: `a_plugin_that_makes_noise_cannot_fill_the_queue_of_the_ui`.

**A2, names.** The title of a plugin is its own choice. Toasts, errors, the pane title and the
question of the password guard showed only the title. Fix: `Title (id)` everywhere (the id is the
folder name and cannot be taken twice). Test:
`a_title_never_stands_without_the_id_that_cannot_be_chosen_twice`.

**A3, hover cards.** A hover card of a plugin looked like one of Patina. Every card now ends with
the line "From the plugin “Title (id)”". Test: `a_hover_card_names_its_plugin_and_a_title_cannot_hide_it`.

**A4, consent of an unsigned package.** The "danger" question of an unsigned or re-keyed package
(`Trust::Unsigned`, `Trust::Changed`) installed it with the rights and targets of the plugin it
replaced (`Need::Keep`): one click that carried over everything. These packages now decide every
right again (`Need::Fresh`). Test: `a_changed_or_missing_signature_needs_an_explicit_yes`.

**A5, what an earlier plugin left.** When the folder of a plugin was deleted outside Patina, its
store and setting values stayed for a new plugin of the same id, and the saved token of an
unsigned plugin is bound to the attribute `unsigned`, so any unsigned plugin of that id could
read it. Fix: a fresh install with nothing installed under the id removes the store and values
first; for an unsigned or re-keyed package the keyring slots of its secret settings are deleted
before the install, and when the keyring is there but the deletion fails, nothing is installed.
Tests: `a_new_plugin_does_not_inherit_the_data_of_an_earlier_one_of_the_name` and
`the_token_of_an_earlier_plugin_is_forgotten_for_a_package_nobody_vouches_for`.

**A6, compiles.** With all plugins compiling at once (F7) a large component takes about 1 GiB
of memory each, so a few of them could use up a small machine. At most two components compile at
the same time; the others wait for their turn within their time limit and are then refused as
busy. Test: `only_a_few_compiles_run_at_once_and_the_others_wait_their_turn`.

**B1, first start cut off.** The renames go in the order data, state, cache, config. After a
failure (a read-only parent, for example) the start returned at once, without the fresh folders
and without the marker; 3.0 then wrote its own files into the new `data/patina`, and the next
start took that folder for one of 2.x and set it aside as `patina.vor-3.0-2`: the user's new data
went aside without a word. Fix: after a failed rename the fresh folders of the folders already
renamed are made anyway, each with a `.format-3` file that the search for old folders skips; the
marker is written only when nothing failed. Test:
`a_start_cut_off_halfway_never_renames_what_3_0_made_meanwhile`.

**W1, tag outside main.** The release job signed and created the GitHub release first;
only the repository and PKGBUILD steps, after that, checked that the tag commit is on `main`. A
tag on another branch (by someone with write access, and approved by mistake) gave a signed release
without its repositories. Fix: the first step of the job fails when the commit is not on `main`
(not in the dry run). The environment `release` with its manual approval stays the gate.

**R1, what survives the hooks.** The hooks of the runner removed the job folder with
`rm -rf`. A job could leave a folder with mode 000 or 500 behind (a toolchain below it, for
example): `rm -rf` of the owner fails on it, the hook said nothing, and the next job started
with `RUSTUP_HOME` or `CARGO_HOME` holding the planted files. The downloaded actions
(`_work/_actions`) also stayed between jobs, and the runner reads `.env` and `.path` of its own
folder at every start. Fix: the hooks make the tree removable (`chmod -R u+rwX`) first; the start
hook fails the job when a folder cannot be emptied; the actions are removed after a job; the
start of the container removes `.env`, `.path` and the actions. `/run` of the container is
`noexec` like `/tmp`, and IPv6 is off. Tests: `ci/test_runner.py` (with a planted tree of
unreadable folders; it fails when the `chmod` is missing).

**R2, the runner and the job share a user.** The runner program and its credentials
(`.credentials*` in `/work/runner`) live in the volume of the job and belong to its user, so a job
that is hostile (a dependency whose build script runs in it) can read the credentials, change
the runner until the next restart and report false results of later runs. No secret is within
reach (the jobs there have none, the token reads only, the network is limited to ports 80 and
443), but a green mark of a tag run could decide a release. Fix: tag runs and pull requests
never use the self-hosted runners (`runs-on` of `checks.yml`; the test in `ci/test_runner.py`
keeps it), so the checks of a release run on GitHub's own machines. Pull requests, the manual
runs and `workflow_call` from `ci.yml` were checked: a pull request never reaches a runner; the
other triggers need write access.

### Checked without a finding

- **Plugin packages.** The reader refuses links, folders, extension headers, long names,
  prefixes, base-256 sizes and duplicates; names are lower-case ASCII without case collisions
  and without a NUL; the size is checked before the content is read; a changed hash list is
  found; the install is two renames; both signatures must verify over one composite message
  with a context, and a flip in either half fails.
- **Repositories.** At most 500 entries and 1 MiB; strict fields; the key is pinned by its
  fingerprint; the index is signed with both signatures; `generated` must not go back; size,
  SHA-256, signer and manifest are checked at download; a downgrade over an installed plugin is
  refused; the URL is https with a DNS name and a limited set of paths.
- **Network function.** https only, an approved name and port, no IP literal, no redirect, a
  header allow-list, gzip bodies capped at their limit, secrets removed from the body and from
  `Location`.
- **WebAssembly memory.** A component with a shared memory is refused at load (the limit would
  not apply to it). Test: `a_shared_memory_does_not_escape_the_memory_budget`.
- **Parsers.** Every file and message parser was run over 31 hostile shapes of about 1 MiB
  (deep nesting, tens of thousands of keys or tables, long strings, wide CSV, long `Include`
  lists) with a deadline of 20 seconds each: no panic, no hang, no stack overflow, nothing
  quadratic in the product (`fuzz/tests/hostile.rs`). libFuzzer ran 3 minutes on each of 20
  targets without a finding. One harness assertion that was too strict was corrected (not a
  defect of the product).
- **Updater.** The release data, the name and the URL of the file must match exactly; the signature
  is checked first and its trusted comment must name the tag; a downgrade is refused also in the
  root step, which reads the package once, with `O_NOFOLLOW`, from a private folder.
- **AI providers.** No redirect, bounded answers, the key only in the `Authorization` header,
  stripped from errors; URLs with a user part or a query are refused. The read-only check of the
  agent refused every form of execution, writing and killing that was tried (`find -exec*`,
  `sort -o`, `date -s`, `journalctl --vacuum*`, `ss -K`, abbreviations, globs).
- **Secrets.** Bitwarden gets its session only through the environment after `env_clear`; the
  KeePass key file is opened without blocking and must be a regular file; no key, token or
  password in a log line; crash reports leave out formatted panic text; Debug of secret types
  is redacted; presentation mode covers every modal and panel (`present_cover.rs`).
- **Policy and files.** The policy file is read through `openat` with a trust check and a broken
  one gives the strictest policy; every read is bounded; every write is atomic or `create_new`
  with mode 600.
- **Workflows.** No `pull_request_target`, `workflow_run` or comment trigger; no value of an event
  is put into a script (names go through environment variables); every action is pinned by its
  commit; the only secrets are in `release.yml`, behind the approval of the environment; the
  default token reads only and the three jobs that write say so.
- **Runner container.** No capability, no new privileges, read-only root, `/tmp` and `/run`
  `noexec`, no Docker socket, one volume, limits for processes, memory (without swap) and cores;
  the registration token is read from the standard input, used once and removed from the
  environment file; the egress rules refuse every private, link-local, multicast and carrier
  address and everything but ports 80 and 443 (and DNS to Quad9); the container may not reach
  the host.

### Residual risks

- **A plugin the user trusts.** Someone who accepts the question for an unsigned or re-keyed
  package and grants the rights trusts that code (the first review's "allow" risk).
- **A repository list has no expiry.** A rollback below the last seen `generated` is found, a stale
  list is not.
- **The runner, until it is one container per job.** A hostile build script in a job of a
  branch or `main` can make the checks of that run report a false result, and read the credentials
  of the runner (they give jobs for the label `patina-ci`, which carry no secret). A release is not
  decided there. A runner per job (`--ephemeral`) closes it, but needs a registration token for every
  job, which no service here can hold safely; so it stays open on purpose and is the reason the
  tag runs are on GitHub's machines.

