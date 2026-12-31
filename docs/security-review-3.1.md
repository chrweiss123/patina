# Security review of 3.1

This is the review of what is new in 3.1 compared with 3.0.0: the vault format 2 with its
session, quick unlock and tools, the hybrid post-quantum code, the rights of the AI agent,
plugin API 7.1 and the settings confirm bar. The reviewers read the code against the claims of
the documents, wrote attack tests in the style of the repository (they stay in the test suite
as regression tests) and ran libFuzzer on the targets that read untrusted bytes. Every finding
was fixed in code. Nothing is left that is only written down, apart from the limits listed at
the end, each with its reason.

Severity is the reviewers' view of the damage if the weakness were used, not of how likely it
is.

## Scope and method

| Area | Looked at |
|------|-----------|
| Vault format 2 | header and seal, HKDF sub-keys, cipher cascade, key commitment, associated data, nonces, rollback counter and keyring, KDF policy and mark, migration from the 3.0 vault and its `.vor-3.1` copy, backup and restore, recovery code, FIDO2 `hmac-secret`, key file |
| Session | quick unlock with the keyring and with the TPM 2.0 (what is sealed, what binds it, what a thief of the files can do), zeroization, locked memory, core dumps, the clipboard, pending accesses, the generator, the health check, error texts, `Debug` output, logs |
| Hybrid crypto | the KEM combiner, the transcript binding, the signature composition, the known-answer tests (the 3.1 changes are tests only) |
| AI agent | the classifier for read commands, the invisible channel, autonomous mode, the panic path, tool calls and prompt injection through pane output, the writers for drafts, runbooks, host notes and case notes, `plugin_data`, event hints |
| Plugin API 7.1 | `commands.patina` and `commands.patina.risky`, `dock.open`, `pane.host`, `files.dialog`, `net_target`, tree and button settings, the 7.0 adapter |
| Settings | the confirm bar and the pending frame: can anything but the user apply a staged change, can a policy-tightening key be loosened |

Fuzzing (libFuzzer, from the seeds in `fuzz/corpus`, no crash or other finding): `vault2`,
`vault_factors` (descriptors and the sealed blob of quick unlock), `hybrid_crypto`, `classify`,
`ai_doc`, `ai_reply`, `plugin7_target`, `plugin7_manifest`, `plugin7_archive`,
`plugin_patina_args` and `plugin_card_args`, 7 to 14 minutes each. New seeds from the review are
kept in the corpus.

## Findings

| # | Severity | Where | Status |
|---|----------|-------|--------|
| V1 | Medium | after a quick unlock the password was not asked for a change of password or a new key | fixed |
| V2 | Medium | a new recovery code and any change of the locks needed no password | fixed |
| V3 | Low | the files of quick unlock and the key from the keyring or TPM opened it for any program of the user | fixed |
| V4 | Low | the TPM and security key tools were found through the user's `PATH` | fixed |
| V5 | Low | a copied secret that still waited on the clipboard was left there at quit | fixed |
| V6 | Medium | the takeover of a 3.0 vault with a security key made a vault without one | fixed |
| V7 | Low | core dumps and debugger attach were off only after the first vault use | fixed |
| V8 | Low | a key file that is a FIFO blocked the opening of the dialog's worker | fixed |
| A1 | Medium | `ip link s dev eth0 down` counted as a read command | fixed |
| A2 | Medium | read commands ran with a relative `PATH` entry (a program of the pane's folder) | fixed |
| A3 | Medium | `git status` and `git diff` ran the filter programs of the repository's own config | fixed |
| A4 | Medium | more secret stores than the deny list knew could be read without a question | fixed |
| A5 | Low | `--file=/dev/zero` and `-O/dev/zero` passed the device check | fixed |
| A6 | Low | the AI's case notes were stored without redaction | fixed |
| A7 | Low | the panic button left a standing "Allow list" level when no run was live | fixed |
| P1 | Medium | a public-only `net_target` name was resolved a second time by a proxy (DNS rebinding) | fixed |
| P2 | Low | non-public IPv6 ranges (`::/96`, `100::/64`, Teredo, ORCHID) counted as public | fixed |
| P3 | Medium | the confirmation card could hide part of an argument (shown 80 characters, accepted 4096) | fixed |
| P4 | Medium | an update could add Patina commands without asking for `commands.patina` again | fixed |
| P5 | Low | a suggested file name with reordering or invisible characters could fake an extension | fixed |
| P6 | Low | `files.open` checked a path and opened it in two steps (a FIFO could be swapped in) | fixed |
| S1 | Medium | a reload of `config.toml` could loosen the level for scripts that the settings page guards | fixed |
| S2 | Low | quitting the settings dialog applied text typed on a page that asks for confirmation | fixed |

**V1, password after quick unlock.** A vault opened with the key of a quick unlock has no
password session. `confirm` returned "fine" in that case, so "change password" and "new key"
took any text as the current password: someone at the unlocked session could set a new password
without knowing the old one. Now a vault opened by quick unlock refuses these changes until the
password opened a session (`Vault::confirm_password`, which also checks that the password gives
this vault's key). The recovery code still needs no password: it is the master key.
Tests: `what_changes_who_can_open_the_vault_asks_for_the_password_also_after_a_quick_unlock`.

**V2, changes of the locks.** Only "change password" and "new key" asked for the password. A new
recovery code (a second, permanent way in), adding or removing a security key or key file, and
"remove all" (which turns a vault with a key into one with the password alone) worked in any
unlocked session. The operations now carry the password and refuse without it; the dialogs show
the field. A backup is left as it is: it only copies the sealed file. Tests: the same test, and
`a_security_key_and_a_spare_are_added_and_removed_with_a_second_press`,
`a_new_recovery_code_needs_the_tick_and_is_shown_once_like_the_first`.

**V3, who may open a quick unlock.** The sealed file sits in the runtime folder and the key in
the keyring or the TPM; any program of the same user can read both (the TPM policy knows the
state of the platform, not the program). The blob is now sealed under a key made from that key
and a random value that exists only in the memory of the running Patina (locked, wiped, never
written; the process is not dumpable). A program that reads both halves gets nothing, and a
restart ends the quick unlock, as it always did. Test: `another_process_with_both_halves_opens_nothing`.
What a thief who has only the files can do: nothing (the runtime folder is a RAM disk, the TPM
object opens only on this TPM with this platform state, and the blob is bound to the vault, the
boot and its expiry). The sealed TPM object has no `userwithauth`, so an empty password cannot
replace the PCR policy; a test pins its attributes.

**V4, tool lookup.** `tpm2_*` (which get the key) and `fido2-*` (which get the salts, and at
enrolment hand back the secret) are now looked for in the folders only an administrator writes
to, not in the user's `PATH`. Test: `the_tools_of_the_vault_come_from_administrator_folders_only`.

**V5, clipboard at quit.** A copy that waited for its time was dropped when Patina ended, so a
clipboard manager kept the secret. Quit now reads the clipboard once and empties it if it still
holds exactly that copy (the same rule as before: never clear what is not ours). Test:
`quitting_with_a_copy_waiting_has_the_clipboard_read_to_clear_it`.

**V6, takeover with a security key.** The new vault was made with the password alone, so a vault
that needed its key lost the requirement silently. The takeover now keeps the key: same
credential and salt, so the same answer; the dialog says it asks for two touches. Test:
`the_import_of_a_vault_with_a_security_key_needs_the_same_key_afterwards`.

**V7, hardening from the start.** `PR_SET_DUMPABLE 0` and a core limit of 0 were set at the first
vault use, after the password had been typed. They are now set when Patina starts.

**V8, key file.** Opening a key file that is a FIFO waited for a writer before the check for a
regular file. It is opened without blocking now. Test: in `bad_key_files_are_refused`.

**A1 to A7, AI agent.** `ip` takes the first command that fits an abbreviation, so `s` for `set`
was a write. Programs of the pane's folder could run through a relative `PATH` entry; read
commands now run with absolute entries only. A repository can configure clean and smudge filters
that `git status` runs: a repository with a filter program is refused, and submodule state is
not read. The deny list for credential stores grew (`gh`, `rclone`, `gcloud`, browsers, chat
programs, WireGuard, OpenVPN, Wi-Fi, keyrings, shell histories, Terraform state and others). The
device check now looks at option values (`--file=/dev/zero`). `case_note` goes through the same
redaction as drafts. The panic button takes back a standing "Allow list" level also without a
live run. Tests are named in the commits; seeds for the `classify` target are kept.

**P1 to P6, plugin API 7.1.** Behind an environment proxy a public-only `net_target` name is
refused (the proxy would resolve it again after the check; IP literals are checked when typed,
so they stay possible). More non-public IPv6 ranges are refused. A value over 80 characters is
refused by `commands.patina` instead of being cut on the card. A longer `[commands] patina`
list in an update asks again. Suggested file names with hidden or reordering characters get no
dialog. A file chosen in the dialog is checked on the opened handle.

**S1 and S2, settings.** A reload of `config.toml` can no longer make the level for scripts,
the lock rules of the vault (idle time, screen lock, longest unlock, pending accesses, quick
unlock, clipboard time), the weekly backup or the offers of the AI agent (autonomous mode, reach,
hints, kept history, readable plugins) looser than the running ones (the same rule as on the
settings page); a toast says so. Ending the
settings dialog without asking drops text typed on a page that asks for confirmation instead of
applying it.

## Checked and not exploitable

- **Vault format 2.** The cipher id, vault id, lock header, record id and a purpose label are
  in the associated data and in the HKDF info of every blob, so a blob does not open in another
  place, role or vault. Each blob has a random salt for its own sub-keys (so a nonce can never
  repeat under a key), a key commitment (HMAC-SHA-512 over the associated data, salt, nonces and
  ciphertext, checked first and in constant time), and the whole file has a seal under a key made
  from the vault key. The two layers of the cascade have their own sub-keys. KDF parameters are
  checked against the policy before any key work; a weaker lock than the authenticated mark is
  refused. The rollback counter is written after the file, the keyring only ever raises it, and a
  restore writes a counter above everything seen. Parsers read lengths with checked arithmetic.
- **Recovery code.** 256 random bits, a checksum of 20 bits only for typing errors, and
  no weaker path: the key is the HKDF input of its lock.
- **Quick unlock.** Single use (the file and the key are removed before the key is used), the
  expiry and boot id are authenticated, the time of the last full unlock travels in the blob, and
  the policy can forbid it or allow only the TPM.
- **Generator.** Kernel randomness through rejection sampling without modulo bias, the word list
  has 2048 distinct words (a test pins it), and results live in locked memory.
- **Health check.** Equal values are found by keyed digests with a key made for the run;
  nothing about a value leaves the check.
- **Pending accesses.** A request that waited for the unlock is never answered without the card,
  whatever the level says; the notice only lists names and times.
- **Hybrid crypto.** The combiner hashes every shared secret, every ciphertext and every public
  key with a label; the signature binds the context length and the message hash for both
  halves, and a half that is valid alone does not make a valid whole. The 3.1 changes there are
  tests (fresh encapsulations, mixed halves, context limits, a rebuilt signature).
- **AI agent.** The classifier lexes the line itself and re-renders it with canonical quoting,
  accepts only bare program names with per-program option lists, and refuses substitution,
  redirection, here-documents, process substitution, `&`, braces, globs, `~`, assignments and
  control characters. The invisible channel uses no shell, an empty environment, no user
  git config, a time and size limit, and the pane's own connection. The engine derives the line
  again before it runs (the model's text is never trusted), live hosts, broadcast and a run that
  saw a possible injection always ask, autonomous mode is never stored and the policy can forbid
  it. Pane output cannot make tool calls: only the model's reply is parsed. The writers create
  new files only, redact again at save and need the user's click.
- **Plugin API 7.1.** Every Patina command needs the right and an entry in the manifest list,
  risky ones get no "always", the policy is checked under both names, `files.dialog` never gives
  the plugin a path, `settings.set` refuses `net_target` and secret keys, button commands must be
  in the plugin's own `[docks]`, and the 7.0 adapter runs the same gated code and cannot import
  what 7.0 never had.
- **Settings confirm bar.** The only ways to apply are the Apply button and Enter on it; no
  plugin, agent or remote path sends those messages, and all writes pass the same clamp.

## Limits that remain

- **Someone in front of an unlocked vault.** Reading and copying values needs nothing more than
  the unlocked session; the new password questions protect the way in (password, recovery code,
  locks), not what is already open. Idle and screen locks are the answer.
- **Same-user programs and the keyring counter.** A program of the user that can talk to the
  keyring can lower the rollback counter. Without a monotonic counter outside the user's reach
  (a TPM counter is not generally writable by a user program) this cannot be closed; the file's
  own counter still catches an old copy while the keyring is intact, and the page says when
  there is no keyring.
- **Locked memory is limited.** The kernel limits `mlock` per process, so values past that limit
  stay unlocked (they are wiped). The Argon2id working memory (256 MiB and more, made from the
  password) is wiped after use but cannot be locked under any normal limit; use encrypted swap.
  Text fields of the GUI keep their own copy of what is typed until it is cleared.
- **Library copies.** `aws-lc-rs`' HKDF and the cipher crates may keep an intermediate key until
  they are dropped; a hash state over a key file's contents lives on the stack until overwritten.
- **TPM mode on the bus.** The key goes between the TPM and `tpm2_unseal` unprotected by a
  session; a physical attacker with a probe on the bus of a discrete TPM would also need the
  sealed blob, which is only in RAM.
- **A TPM sealing takes seconds** on the thread that locks the vault (availability, not
  secrecy; the key is wiped first).
- **The old 3.0 vault and its copy** stay on disk after a takeover, on purpose: Patina never
  deletes the last copy of someone's secrets. They keep the old password and the weaker
  derivation, so the handbook says to delete them once the new vault is checked.
- **Secrets in ordinary file names (AI agent).** The deny list is by name; a secret in a file
  with an ordinary name can be read by `cat` and sent to the approved provider. A content check
  is impossible, and asking for every read would make the agent unusable. The policy key
  `ai.agent.read=ask` makes reads ask, and so do the levels of a pane.
- **Free-form secrets in redaction.** Redaction of transcripts, drafts and case notes is pattern
  based. Saving a transcript asks by default, drafts are reviewed, and the case note of the agent
  is the one entry stored without review (now redacted).
- **Proxy users and `net_target`.** A public-only name is not usable behind an environment
  proxy (Patina cannot pin the address the proxy connects to); an IP literal is.
- **Edits of `config.toml` while Patina is not running** are the file's own truth at the next
  start, as in 3.0; a reload while it runs can only tighten the vault and agent rules (see the final pass below).
- **Tests that count locked pages.** `the_process_has_no_core_dumps_once_a_vault_is_used` checks
  that the vault key could be locked; run inside one process with many threads (`cargo test`) the
  per-process limit can be used up by other tests. The CI runs one process per test.

## Final pass before the release

A second pass, by four reviewers who each took one area and one who read only the source, found
more. All of it is fixed, with a test for each; the CHANGELOG lists it.

- **AI agent (blocker, fixed).** A submodule of a hostile repository could carry its own
  `filter.*.clean` program and set `ignore = none` in `.gitmodules`; a plain `git status`,
  `git diff`, `git log -p` or `git show` then ran the program without a question. Submodules are
  now always ignored for these commands, and `--dirty` and `--ignore-submodules` are denied.
  Also fixed: `git branch -- name` counted as a read; a credential glued to a short option
  (`grep -f.ssh/config`) was not denied; the agent's folder listed and read `id_rsa`, `*.pem`,
  `*.kdbx` and similar names; a link on an ssh host was not resolved before a read command ran.
- **Plugins.** A command a plugin or a script started counted as a user action, so a plugin
  could open its sidebar without `dock.open` (and around a `never dock.open` line). An update
  from a trusted source could add Patina commands unseen. A `net_target` could carry a default
  address. `commands.run` had no rate limit. Some IPv6 forms (6to4, local NAT64, `3fff::`) were
  counted as public.
- **Settings and policy.** A policy `max_clipboard_seconds` of 300 or more meant "no rule", so
  "never clear" won. A reload of `config.toml` could loosen the lock rules, quick unlock, backup
  settings and the agent's autonomous mode; it can only tighten now. The backup folder travelled
  in exported settings files.
- **Vault.** A lock during a rekey or a creation dropped the new recovery code. A restore twice
  in a second overwrote the first copy kept. The counter unlocked the keyring on its own, and
  the quick unlock was stored on the interface thread.

Limits that remain after this pass:

- **The key derivation ceiling** (4 GiB, 16 passes) is above the largest preset (2 GiB, 6
  passes). A hostile vault or backup file can cost a minute or more of work after the password
  is typed; the memory check refuses what cannot be allocated. A lower ceiling is a format
  decision for a later release.
- **Adding or removing a second factor writes several times.** If a later write fails, the user
  gets an error and the old and the new lock both remain, so a new security key is not yet
  required. One atomic change of all locks is planned for 3.2.
- **Text in a vault entry** (user, note, place of use) may contain bidirectional format
  characters; they are shown as they were typed. The names of entries are ASCII only, and the
  card that asks for an access is safe.
- **The read-only link check on an ssh host** needs `readlink -f`; a host without it (a router)
  cannot be asked, and the line runs as before.
- **Weekly backups are not rotated**; the folder grows by one file a week.
