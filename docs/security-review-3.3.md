# Security review of 3.3

What is new in 3.3 and security relevant, read against the code by a reviewer who did not write
it. The reviewer attacked each part like an adversary (a hostile remote host, a hostile program in
a pane, a hostile redirect, a hostile note or entry), wrote the attack tests in the style of the
repository (they stay in the test suite as regression tests), and fixed every real finding with
the smallest local change. Severity is the reviewer's view of the damage if the weakness were
used, not of how likely it is.

## Scope and method

| Area | Looked at |
|------|-----------|
| System state (`modules/checks/state.rs`, `state_app.rs`, `engine::exec_agent`, `[checks] state_*`, right `ssh.state`) | the constant command and the login shells it passes through, the parser with hostile output (size, lines, control, bidi and invisible characters, fake and out-of-range values, a line that passes for another), the `[stderr]` marker, the direct session's options and the host key check, option injection through host and user names, the cache and the host identity, a run that never ends, the policy, presentation mode, logs |
| "Open SSH pane" from a typed command (`hosts/detect.rs`, `hosts/launch.rs`, `session.rs`, `menu_app.rs`) | the command line read from `/proc`, races and spoofed command lines, `-J` and `-i` values, the hop limit, identity files (links, loops, folders, FIFOs, devices, foreign owners), options that must never be passed on |
| Host note and inventory writer (`host_note_app.rs`, `host_note_card.rs`, `inventory_app.rs`) | host names as paths, patterns and control characters in names, file mode, atomic write, a linked `inventory.json`, size limits, the Markdown of a hostile note, presentation mode |
| Updater redirects (`updater.rs`) | user info, ports, IP literals, case, trailing dots, IDN and look-alike characters, percent escapes, fragments and backslashes, `http` downgrade, relative and scheme-relative `Location`, loops, the host header |
| Report masking (`report.rs`, `evidence/redact.rs`) | a second round of probes for leaks the first round did not list: other spellings of addresses, secrets in headers, flags and dumps, key material, names in other shapes |
| Password table (`vaultui/table`) | the shortened URL / used-by cell and its tooltip: secrets and look-alike tricks in addresses |

## Findings

| # | Severity | Where | Status |
|---|----------|-------|--------|
| S1 | Low | the tooltip of a shortened address in the password table showed `user:password@` (the cell hid it) | fixed |
| S2 | Low | a `name:password@host` without a scheme was shown in the table; a `\` hid the real host of `https://evil.example\@github.com/` behind `…@github.com` | fixed |
| S3 | Low | a foreground command line longer than 64 KiB was read cut: a typed `ssh` line could lose its later `-J` or `-i`, and "Open SSH pane" then connected another way than typed | fixed |
| S4 | Low | presentation mode showed unit names and mount points on the system state card (`customer-x-import.service`, `/srv/client-y`) | fixed |
| S5 | Low | the report kept `Cookie:` / `Set-Cookie:` values, `psk` values, `docker login -p` passwords, ssh key fingerprints and ssh public keys | fixed |

### S1, S2 Address text in the password table

The cell for the URL / used-by column cuts the path and query first and never shows a
`user:password@` before the host. The tooltip, which holds the whole address, did not follow that
rule. It now comes from the same function (`short_place` with room for the whole text), so the
credential part is `…@` in both. The function now also hides the part before an `@` of an address
without a scheme when it holds a `:` (`admin:hunter2@10.0.0.5`), and the host ends at a `\` as
browsers read it (`https://evil.example\@github.com/` shows `evil.example`, not `github.com`).
Tests: `a_backslash_does_not_hide_the_real_host_and_a_scheme_less_password_is_not_shown`,
`the_tooltip_never_holds_a_password_of_the_address`.

### S3 A command line read cut

`read_cmdline` read at most 64 KiB of `/proc/<pid>/cmdline` and went on with what it had. For a
long `ssh` line the parser then saw fewer options than typed. It now reads one byte more and
treats a line that does not fit as not readable (every user of the foreground command gets
"nothing", never half of a line). Test: `a_command_line_that_does_not_fit_is_not_read_cut`
(a real process with two 32 KiB arguments).

### S4 The state card in presentation mode

The card masks host and user names like every text, but the names the host chose (units, mount
points) are not names Patina knows. In presentation mode the card now shows the counts and
percentages only (`[unit]`, `[path]`). Test: `presentation_mode_masks_host_names_in_the_state_lines`.

### S5 Report masking

Probes that leaked, now masked: `Cookie: …` and `Set-Cookie: …` (the rest of the line),
`…psk: value` (the key list of the secret detector), `docker|podman|helm … login … -p value`
(not `docker run -p 80:80`), `SHA256:…` and `MD5:…` fingerprints, the base64 of an ssh public key.
The probes that already held (other spellings of addresses with leading zeros, ports and prefix
lengths, bearer and basic headers, tokens of the known providers, private key blocks, names in
other cases, in URL escapes and inside longer words) stay as a second probe test
(`nothing_personal_survives_the_second_round_of_probes`).

## What was attacked and held

**System state.**

- *The command.* One constant, printable ASCII without `'`, `!` and `\`; no host name, user name
  or setting goes into it, so there is nothing to quote. It is the only argument after
  `-- host`, so no option can stand where a host is.
- *Options and names.* Host and user come from `Launch::command` (validated again); a host or user
  that reads as an option, has a blank, a control character or a pattern is refused before any
  process starts. `target` refuses anything whose second last argument is not `--`.
- *Channel.* Over the shared connection every login is off and the fall-back connection goes
  nowhere (`127.0.0.1:1`, no proxy, one attempt); a pane with its own `-J`/`-i` never shares, so
  the state never runs for it by itself. The direct session (a click) has `BatchMode=yes`,
  `StrictHostKeyChecking=yes`, `UpdateHostKeys=no`, no forwarding, no local or remote command, a
  5 second connect time and a 10 second limit; the options come before the host, so the
  configuration's values for them lose.
- *Hostile output.* At most 64 KiB (more is "too large" and the process is killed), 400 lines of
  1 KiB, known line tags only, counts and names cut to one clean line (escape sequences, bidi and
  invisible characters go, a name is at most 60 characters), numbers range-checked, at most 50
  units and 64 file systems, stderr ignored after `[stderr]`. Text with escape sequences cannot
  reach the card as control text; placeholders of our own texts in a name only change that name.
  Test: `nothing_a_host_prints_reaches_the_card_as_control_or_reordering_text`.
- *Cache.* Keyed by host name without brackets, dot and case, user and way (port); two users or
  ports of one address are two hosts; at most 256 entries, 5 minutes, a late answer of an ended
  run is dropped, one run per host, at most 4 at once by themselves. Nothing is logged.
- *Policy.* `deny = ["ssh.state"]` and a switched-off module stop both the automatic run and the
  click; the settings are read-only under the policy.

**"Open SSH pane".** `-J` hops pass the host and user checks of every host, have no comma, blank,
option or `ssh://`, at most 8; `-i` needs an absolute path, no control characters, at most 4096
bytes, and a regular file of the user at the moment the pane opens (links are followed as ssh does;
loops, dangling links, folders, FIFOs, devices and files of root are refused). `-o`, `-F`, `-L`,
`-D`, a second `-J`/`-i` and every other option are never passed on and the user is told; a value
that fails a check opens no pane and the notice names no path. A typed line that is not the pane's
own connection (another host) gives no extras. Test:
`only_a_regular_file_of_this_user_is_an_identity_file`.

**Host note.** The host name is only text in one entry of `inventory.json` (`Note: <host>`, one
host, no pattern, no list): no file is made from it. The write reads the file again, refuses a
file with entries Patina cannot use or one another process changed, writes a temporary file
(mode 600) and renames it; a link at the path is replaced, its target is not written. The text is
cleaned (no control or invisible characters), bounded, and a paste is bounded before it reaches
the editor. In presentation mode the card shows the host masked and the note's text behind the
editor's hide format, and the host card shows no note text at all. Links of a note need a click and
go through the check that asks for look-alikes and user information. Test:
`hostile_names_and_texts_are_refused_or_cleaned_and_a_link_is_not_written_through`.

**Updater redirects.** Every hop is parsed once with the same parser the client connects with and
must be `https`, the default port (or none), have no user info and one of four exact host names
(so no IP literal, no look-alike, no IDN, no trailing dot; case is ignored). A relative `Location`
stays on the server that sent it; `//host`, `\\host`, a bare word, `?x`, `#x`, a capital `HTTP`
scheme and anything else is refused. At most five hops; a loop ends; a refused hop is not
requested; the message names nothing of the target. The client itself follows no redirect
(`max_redirects(0)`). Tests: `odd_spellings_cannot_smuggle_another_host_past_the_redirect_list`,
`a_location_is_never_resolved_against_another_host_than_the_current_one`.

## What stays, and why

- **A host can lie.** Whoever controls a host controls what the state card says about it (a full
  disk shown as empty). The card only shows, flags and never acts, and says "read once over the
  ssh connection". A lying host is the user's problem already in the terminal next to the card.
- **Look-alike letters in names a host chose.** A unit name with a Cyrillic letter reads like
  the Latin one. Text is cut to one line, stripped of bidi and invisible characters, and the
  card is decoration; a confusables table is not part of a one-line cleaner. Unicode tag
  characters (which emoji flags of Wales and Scotland need) and the soft hyphen are kept.
- **A program of the same user in the pane.** The command line of the foreground process is what
  the process says about itself. A program that rewrites its own command line to `ssh -J x host`
  and is in the foreground of the pane can make the next "Open SSH pane" use that hop. It runs as
  the user already and could open the connection itself; the hop has to pass every check, the
  host has to be the pane's host, and ssh checks the host key of the hop as always.
- **Addresses in the password table are text the user stored.** Path and query (a token in a
  query) are shown as stored in the tooltip, as in the details of the entry, and masked in
  presentation mode. Only `user:password@` is credential by form, and that is never shown.
- **The report cannot know every secret.** It masks what it can recognise; an OAuth `code=` or
  a free-text password in a sentence is not recognisable (a status `code=0` is the same text).
  The preview before sending shows the cleaned text.
- **An asset host of GitHub that is not in the list** makes an update fail closed with a message
  until a release adds it; that is the intended direction of a failure.

## Tests

Listed at each finding; all run in the normal test run (English and German). No fuzz target was
added (no new parser of untrusted bytes) and libFuzzer was not run for this review.
