# Fuzzing

Fuzz targets for the parts of Patina that read input it does not control: program
output, its own files and pasted or typed text. Every push runs them over their seeds on
stable (`tests/seeds.rs`, job "Fuzz targets over their seeds" in
`.github/workflows/checks.yml`). The full CI (`.github/workflows/ci.yml`, four shard jobs)
fuzzes each about two minutes, the nightly run (`nightly.yml`) fifteen minutes.

Targets (90):

- `terminal`: Program output through the PTY tap, the keyboard-mode stack guard and the OSC 133 scanner into the terminal (OSC 52 off, kitty keyboard modes on; the only bytes added are the pops right after a push past the limit), with images (kitty graphics, Sixel) placed on the grid, then titles, colour and size answers, command blocks, OSC 8 links, plain URLs and the prompt's `user@host` as the GUI handles them
- `blocks`: Command blocks from OSC 133 marks and from guesses without marks, on a small terminal that scrolls, is resized and cleared (steps as bytes `0xF0..=0xFB`, see `src/blocks_marks.rs`): the blocks stay ordered and consistent, what is drawn, the header and the jumps stay in the viewport and on the right blocks, the texts keep their caps, and the scanner finds the same marks however the stream is cut
- `config`: `config.toml`; what Patina writes must read back to the same settings; the `[keys]` table as keymap
- `session`: `session.json`: validation, restoring the pane layouts, saving again (`recovery.json` has the same format)
- `run_marker`: The run marker `running` in the state folder (crash detection): never panics, what reads as a marker writes back to the same marker within 256 bytes
- `hosts`: `hosts.toml` (host lists); write and read back
- `snippets`: `snippets.toml`; write and read back
- `rules_toml`: `rules.toml`; write and read back the same rules (problems and switches included), the export copy has automatic off; the active rules run against a block whose output is the input, and the commands of the hits take their values
- `rule_placeholders`: The values put into a rule's command (first line: the command, then `name=value` lines): cleaned values are one shell word that reads back the same, a command never gets control characters or more than a pane takes at once, and what the check accepts renders
- `layouts`: `layouts.toml` (saved layouts); write and read back, every layout opens as a valid session
- `theme`: Custom colour scheme files (first line: file name stem, then the content)
- `ssh_options`: The command line of a typed ssh connection as "Open SSH pane" takes it over (`-p`, `-l`, `-J`, `-i`, `user@host`): host, user, jump hops and identity path pass their checks, and the argument vector built from them holds nothing but those four options in front of `-- host`
- `host_list`: The host list of "Open hosts" and the ssh/tsh command line of a pane
- `link_guard`: The OSC 8 link guard (first line: target, then the visible text) and the URL helpers
- `chord`: Shortcut texts and the keymap built from them
- `prompt`: The `user@host` of shell prompts (one text left of the cursor per line): only exact, valid names, only prompts that end at the cursor
- `ioc_list`: IOC lists of log highlighting (first byte: bit 0 picks CSV, the rest the room for entries; then the file): entries stay within the room and the length limits and never hold white space, control or hidden characters; each line as a terminal row: the IOC and detector matches are ordered, without overlaps and inside the row, IPv6 matches read as addresses, hashes are hex words of 32, 40 or 64 digits
- `preview_markdown`: Markdown files of the file preview (any bytes): the blocks and inline parts stay within the node limit, nothing nests deeper than the limit, every image path is relative, and the work stays bounded
- `preview_structured`: JSON, YAML, CSV and whole files of the file preview (first byte picks the reader, the second the file name): trees stay within the depth, value and scalar limits, tables within the row, column and cell limits, a YAML anchor, alias or tag is never read
- `timestamp`: Timestamps in terminal text (first byte: "now" and the local offset; each line a row): Unix times are whole runs of 10 or 13 digits naming 2001 to 2100; the timestamp under a column holds it, lies inside the row and parses alone to the same moment, after 1970 and before the year 10000
- `tzif`: TZif files of the time zone database, or (not starting with `TZif`) the POSIX TZ rule of a minimal one: at any time an offset within 26 hours and a short printable abbreviation
- `instance`: Requests of a later start on the single-instance socket: only the two commands with an absolute folder and a plain token; what is accepted reads back the same
- `session_protocol`: The messages between the window and the session service that keeps shells running (first byte picks: frames to the service, frames from it, or layout pieces and the output ring; frames as a `u16` length and bytes): a decoded message encodes to a frame within the limits that decodes to the same message, strings stay within their limits without NUL, a layout never grows past 1 MiB, and the ring keeps a suffix of the output within its size that starts at a character boundary once something was dropped
- `kitty_graphics`: kitty graphics commands (one APC body per line, split in two pieces): control keys, chunks, base64, zlib, PNG and raw pixels within small limits, carried out on a small terminal; replies have the fixed form
- `kitty_keys`: Keys in the kitty keyboard protocol (key, position, modifiers, event type, flags, typed text): without flags every key keeps its classic bytes; every sequence is well formed and reads back to its modifiers and event type; the text never carries a control character
- `sixel`: Sixel image data: colours, repeats, raster size, bands; the image stays inside the limits and the work is bounded
- `when_expr`: `when` expressions (two, separated by a NUL byte): never panics, what parses writes back to an equal expression, evaluation is deterministic, and "cannot overlap" is never wrong
- `core_chord`: Shortcut chords (one per line, bare or `command=chord`): every chord reads back from both text forms; the lines with a command are the `[keys]` overrides of a keymap, which never fail and write back what they applied
- `core_args`: The JSON of the typed arguments of a command: what is accepted writes back, reads again and holds every bound
- `fluent_text`: Fluent `.ftl` catalogues of modules and plugins: a refused file comes with 1 to 16 errors and changes nothing, an accepted one stays within the limits and formats every message to a bounded, non-empty text
- `layout_json`: The layout tree (windows, pages, splits, stacks, docks) as JSON: strict validation within the node, depth and size limits, and what is accepted writes back to the same tree
- `inventory_json`: `inventory.json` (hosts, tags, groups, notes, host info): what is kept is within the limits, every kept host is usable, and what is written reads back to the same value
- `mark_pattern`: The patterns of plugin marks: never panics, an accepted pattern is short, round-trips through JSON and is accepted again by the constructor
- `bar_layout`: A bar layout (the items of the bars): never panics, an accepted layout is valid and round-trips
- `lua_script_load`: A Lua script as `main.lua` of a plugin (API 7) that holds every right: it loads or is refused (text only, no bytecode), and its calls (`init`, a command, a view, marks) end by their answer or by a limit within seconds, without a panic or a hang
- `plugin7_manifest`: `plugin.toml` of plugin API 7 (strict parser): accepted input keeps every limit, rights and dock lists agree
- `plugin7_target`: the address a user types for a `net_target` setting of plugin API 7.1 (first byte picks the schema): an accepted address is in its normal form, on an allowed port and name, and private only if the schema says so; with the top bit set the rest is the rows of a `tree` setting: within the limits, colours only of the design, kept in a form that reads back the same
- `plugin7_archive`: `.patina-plugin` packages of API 7 (hash list, hybrid signature) and the signed repository list `index.json`: only the named members, within their limits, written and read again the same
- `plugin_counter`: the number a plugin sends for a counter item of a bar (a whole number or a small JSON object): a reading has a known colour, the same text gives the same reading, a text over the limit gives none
- `plugin_patina_args`: the arguments a plugin hands to a command of Patina (API 7.1): typed by the command's spec or refused; what is accepted has a name for the rights engine without control or invisible characters, within a bound
- `plugin_card_args`: the arguments on the button of a card a plugin builds (API 7.1): accepted only within every bound, never named `match`
- `plugin_repos`: `plugin-repos.toml` (the user's repositories, the lists accepted from them, the repositories looked at daily and the trusted sources; the user may edit it by hand): every kept entry has a valid address and key within the limits, no choice is stored twice, and what is written reads back as the same file
- `plugin_store`: The store file of a plugin's key-value store (plugin API 3; the plugin decides what is in it): an accepted file has only valid keys, its size is counted right and it is written back to a file that reads the same; anything else is corrupt or of a newer format, never a panic
- `system_state`: The output of the read-only command that reads the state of a Linux host (first byte: the file system threshold and which checks are on, then the output): kept units, file systems and numbers stay within the limits, names are one short line, file systems come fullest first, and the lines of the card never panic
- `host_info`: `host-info.toml` (host notes and documentation links): what reads writes back to the same entries, every kept entry has a host pattern or list, a clean text and only http(s) links, and the Markdown of a text links only to http(s)
- `library_manifest`: Team libraries (first byte: the kind of an item file, then text): `patina-library.toml` reads into a manifest that writes back to the same, an item file's canonical text is canonical again, paths of the layout keep their kind and a shared plugin key reads back from its file name
- `library_conflict`: The three-way merge of a team library (base, mine and theirs for four items, then a choice per conflict): one-sided changes merge, both-sided ones wait for a choice, and no version that differs from the base is ever lost unless the user chose the other one; the next publish sends exactly what differs
- `compare_output`: The output comparison of the broadcast (command, NUL, raw bytes of a pane): the extracted output holds no control or hidden characters, normalising keeps the line count, is bounded and changes nothing the second time, equal outputs share a group and the largest group is the reference, the copied reports have balanced code fences
- `broadcast_filter`: Broadcast patterns (first line) against panes (`host TAB name` per line): case never counts, `*` takes every host, a host matches itself; or a saved-selections file (starting with `{`): what is kept keeps every rule and reads back the same after writing
- `classify`: Commands the AI agent proposes (any text): never panics; a line with a dangerous construct (redirection, substitution, variables, background, groups, globs, hidden characters, programs that run or write, find/git options that run or write) is never a read command, a credential path is always denied, and what reads is a plan whose canonical line reads back as the same plan
- `ai_reply`: Answers of AI providers (first byte: bit 0 picks Ollama's JSON lines or OpenAI's server-sent events, bit 1 a model list): the text shown while it streams is exactly the answer and stays within its cap, listed models are valid names, sorted, without duplicates; the commands extracted from any text (offered for the input, never sent) stay within the limits, are trimmed, unique and never hold control or hidden characters but line breaks and tabs
- `confluence_storage`: Markdown to the storage format of Confluence (documentation from command blocks, saved as `.xhtml` or uploaded): always well-formed, only the elements and attributes the converter writes, no HTML of the input passed through, every character escaped or in CDATA, links only to `http`, `https` and `mailto`, the output linear in the input
- `search_index`: The semantic search's index files (`index.jsonl`, a `0xFF` byte, `vectors.f32`; read a second time with the vectors' checksum put into the head): reading stays within the limits and refuses numbers that are not finite, what is read writes back to files that read back the same, a search returns at most what was asked for, best first
- `tunnels_toml`: `tunnels.toml` (SSH tunnels): read, write and read back unchanged; the ssh command of every tunnel is built only from checked values (the host last, after `--`, no argument empty or with control characters), and the strictest policy lets none start
- `serial_profile`: `serial.toml` (serial consoles) and the lines of its settings editor: read, write and read back unchanged; every profile kept names only a device Patina may open (`/dev/tty*`, `/dev/rfcomm*`, `/dev/serial/…`, never with `..`), a speed with a termios constant and a name that passes the host name checks
- `workspace_file`: `workspaces.toml` (workspaces): read, write and read back unchanged; every workspace kept stays within the limits, its host entries are valid ssh targets and its environment variables pass the checks of a profile's
- `wireguard_conf`: WireGuard `.conf` files (the import of the pane VPN): strict and bounded; an accepted file stays within the limits, its profile goes through `vpn.toml` and the namespace helper's argument unchanged, its keys through the keyring text unchanged and never into `vpn.toml`
- `vault`: The vault file of Patina Secrets (`secrets/format.rs`; first byte picks: a key and a whole file, or a decrypted plaintext): never panics, the Argon2 parameters are checked before any key work (never run here), only an authentic file is decrypted, and entries that decode encode back to exactly the same plaintext
- `vault2`: The vault file of the vault format 2 (`secrets/vault2/`; first byte picks: a vault key and a whole file, or a decrypted entry): never panics, the Argon2id parameters of every lock are checked before any key work (never run here), only a file whose seal, commitments and tags are authentic is opened, and entries that decode encode back to exactly the same plaintext
- `vault_keys`: The file beside the vault that keeps the keys of KeePass files that unlock with the vault (`secrets/vault2/keyfile.rs`; first byte picks: a vault key, a vault id and a whole file, or a decrypted plaintext): never panics, only a file sealed for this vault and this vault key opens, and a plaintext that decodes encodes back to exactly the same bytes
- `vault_factors`: The second-factor descriptors of the vault (FIDO2 and key file; first byte picks: a descriptor, the header of a quick-unlock blob, or a seal and open round trip of a blob): never panics, a descriptor that decodes encodes back to the same bytes, a blob header is bounded and strictly parsed, and a blob opens only with its key, its expiry, its vault id and its boot id
- `kdbx`: KeePass databases and key files (`secret_providers/kdbx/`; first byte picks: a derived key and a whole file, a key file, a decrypted payload plain or gzip, an XML document, KDF parameters): never panics, the KDF parameters are capped (never run here), only a file whose header and blocks authenticate is decrypted, listed entries have unique ids and capped texts, a list never carries a password
- `editor_input`: The input editor (its text, then after a `0xFF` byte an input history file): Enter sends a clean paste and one Enter (bracketed: the text between the markers; plain: a carriage return per line), and Patina's copy of the command line sees exactly the text; what the history keeps (never a line starting with a space or with control characters) reads back the same after writing; the colours cover every line on character boundaries, bracket and quote pairs are of one kind, suggestions come from the history or snippets; the key mapping never fails
- `meter`: The performance meter's readers of `/proc` and `/sys` (CPU, memory, load, pressure, network, disks, processes, thresholds) and its value formatting, which keeps every value within four characters
- `evidence_log`: Evidence log files (also changed by hand, also the plain logs before 0.13): what is read writes back to a log that reads back the same, every written line is a record, header or footer line without control characters, the export has balanced code fences and no control characters; the same bytes as a script for the framer (steps as bytes `0xF0..=0xF7`, `0xFE`, `0xFF`, see `src/evidence_files.rs`): stamps never go back, texts are clean and within the line limit, the records read back the same, and the input after a password prompt never becomes part of a record
- `case_file`: Case files (JSON lines in a SHA-256 hash chain, also changed by hand): reading is deterministic and bounded, the entries before the first broken one write back to lines that read the same and form an intact chain, an entry appended keeps it intact, both exports render (the JSON one with the same head hash) and redacting everything leaves no host or user of the case in its fields
- `redact`: The redaction of exports (first byte: the categories, then own patterns up to a NUL, then text lines): without a category nothing changes, and with tokens and passwords or IP addresses ticked a password, a token and an address added to a line never survive
- `text_tools`: Any text as a line of terminal output and as pasted text: host names found in it are valid for ssh, ordered, in bounds and never inside a URL; cleaning up a paste is done after one round; a Markdown fence is longer than every backtick run inside
- `export_file`: `.patina-export` files (Settings → Export & Import): only the allowed member names, sizes and counts, a description that matches the content, written back to the same content
- `bars_toml`: `bars.toml` (the order of the bar items, the places of the views and the widths of the docks): reading never fails, every item kept has valid ids and stands once, the lists stay within their limits, every width is within its limits, a file that cannot be used keeps nothing, and what is written reads back unchanged with nothing dropped
- `modules_toml`: `modules.toml` (the modules switched on or off): reading never fails, only valid module ids with a yes/no are kept and at most 512, a file that cannot be used keeps nothing, and what is written reads back unchanged with nothing dropped
- `rights_toml`: `rights.toml` (the answers kept "Always"): reading never fails, a record is kept only with a right of the catalogue, a valid subject and a clean resource, a file that cannot be used keeps nothing, what is written reads back unchanged, and the engine takes no more than it was given
- `policy`: The system policy `/etc/patina/policy.toml` (also its plugin repository and tunnel tables): parsing is deterministic, problems are short plain lines, a broken file gives the strictest settings, and the strictest settings never allow what a parsed policy does not
- `tmux_control`: The tmux control-mode stream from a host (first byte: how the stream is cut): the same events however it is cut, lines, reply blocks and names within their caps, tmux's output escaping reads back; every layout string that parses gives a grid with exactly its panes, also when it is applied onto the grid of another layout (or nothing changes); command lines built from the input are one line of fixed words, numbers and hex digits; the lines of the input inside a reply block never end it early (only the `%end`/`%error` with its `%begin`'s time, number and flags does)
- `table_parser`: The output of a command block for the table view (first byte: the sort; with an odd first byte the first line is the filter): read as CSV/TSV, JSON array, JSON lines or JSON tree within the row, column, size and depth limits, every row has one cell per column and no hidden characters, filtering and sorting give an ordered subset, the CSV copy reads back to the same rows and the Markdown copy keeps one line per row and one separator per column
- `runbook_parser`: Runbook Markdown files (`runbook.rs`), which may come from someone else: the step, text and title limits hold, every step is bounded and free of control and invisible characters other than tab and line break, the items show every step once and in order, and a step with values builds a command with each value as one quoted word (or a reason why not)
- `sftp_replies`: What an SFTP server sends to the file browser (the server's side of the stream): packets over the size limit are never taken, replies that parse keep the handle, name and count limits and write back to the same reply, and the client keeps its promises on the same bytes: a listing within the entry limit with only plain one-component names in order, a read never more than asked for
- `link_protocol`: The parsers of the end-to-end protocol of remote access (crate `patina-link`; first byte picks: frame header, relay frame, relay byte stream, control message, public identity, text forms of fingerprints, relay addresses and access keys): never panics, every decoder is canonical (what decodes encodes to the same bytes), random certificates never verify
- `hybrid_crypto`: The hybrid primitives of the protocol on their own (KEM ML-KEM-1024 + FrodoKEM-1344 + X25519, signature Ed25519 + ML-DSA-87; first byte picks the object, the rest are position/value edits of a genuine key, ciphertext or signature): what the parsers accept encodes back to the same bytes, a changed ciphertext never gives the secret of the original, a changed signature or verifying key never verifies, a fresh signature verifies under exactly its context and message
- `link_handshake`: The handshake state machine (first byte picks: arbitrary bytes as message 1, 2 or as a transport frame, or a real handshake whose message 1, 2, 3 or a transport frame is changed by edits of a 24-bit position and a value, which reach every byte of the 107 KB messages with FrodoKEM-1344): an offer without the post-quantum suite is never accepted, no changed byte ever completes a handshake or decrypts, an unchanged handshake always completes, a frame is never accepted twice
- `link_pairing`: Pairing (first byte picks: text as a pairing code, arbitrary bytes as P1 or P2, or a real pairing whose P1, P2 or P3 is changed, by the same edits): codes read back the same in both forms, no changed byte ever completes a pairing, an unchanged pairing gives both sides the same SAS and pair secret
- `team_entry`: The team log of relay management and the shared storage (crate `patina-link`, `team`; first byte picks: entry, proposal, action, storage envelope, object plaintext, admin code, or a run of up to 12 actions by five fixed devices against one in-memory relay): never panics, every decoder is canonical, random entries never verify, admin codes read back the same; in a run a refused entry changes nothing, the team never loses its last Active Admin, nobody who lost READ holds a folder's current key without a rekey being flagged, and a client verifying the produced log reaches the same state
- `team_wire`: The bodies of the relay's `Team`/`TeamReply` frames (first byte: request or reply): never panics, within the caps, canonical
- `share_messages`: The messages of live sharing inside an end-to-end session (`remote/share/proto.rs`) and the viewer's side of them: never panics, the decoder is canonical and reads back what it wrote, a screen draws with the viewer's own fixed sequences only (no string sequence of a program), pasted text is told from keys however the input is cut
- `shell_messages`: The messages of the kept shells of a paired device (`remote/paths/shell_proto.rs`): never panics, the decoder is canonical and reads back what it wrote, a listed name or host has no control or invisible character and is at most 48 bytes
- `relays_toml`: `relays.toml` (relays and paths of remote access) and the typed listen addresses of the direct path: read, write and read back unchanged with nothing dropped; every relay kept is usable (an IPv6 host a real address, the pinned fingerprint 16 groups of four hex digits), names and devices once each, routes only to registered relays, and no listen or direct address is unspecified (not even as `::ffff:0.0.0.0`) or without a port
- `relay_invite`: Invitation lines of `patina-relay` (`patina-relay://host[:port][/path]?mode=…&fp=…&code=…`) and every line as an entry `name=<line>` of the policy's `preset_relays`: an IPv6 host only in brackets, a fingerprint of the right length, a valid mode and code, one form of the line reads back the same, an accepted line is a relay `relays.toml` keeps, and preset relays are usable and allowed by the policy
- `decoder`: The decoders of "Decode selection" (first byte: one decoder, or with bit 7 a chain of up to eight picked by the next bytes): every result stays within the output limit, the byte decoders never grow their input, ROT13 undoes itself, the hex dump keeps its size, the input encoded as base64 (both alphabets), hex, percent escapes, gzip, zlib and deflate decodes to exactly itself, a chain never has more steps than allowed and a step back shows the step before
- `ioc_search`: The IOC search (also of defanged text) and the IOC marks of terminal rows: every value is of its kind (IPv4 four decimal parts up to 255, IPv6 addresses parse, domains pass the domain rule, hashes are hex of their length), unique, counted and within the limits; refanging never makes a text longer and a value reads back from its defanged form; the exports have one line or JSON object per value; the marks of a row are ordered, without overlaps and inside the row

The code is in `src/`: one function per target. Patina is a binary crate, so `src/lib.rs`
compiles its modules from `../src` into this crate (see the comment there). Besides "no
panic", the targets check what the code promises: the terminal gets the bytes unchanged,
no program reaches the clipboard, titles are plain text, the link guard never lets a
non-web target through and never opens a link without asking when the text shows another
host, accepted hosts can never be read as an option of ssh, files Patina writes read back
to the same value.

## Running locally

Without nightly: `tests/seeds.rs` runs every target on stable over the seeds, the saved
regressions and a fixed sequence of simple mutations (`FUZZ_ROUNDS=<n>` per seed, default
300). No coverage guidance, but a quick check of the targets and their checks:

```sh
RUSTFLAGS="--cfg fuzzing" cargo test --manifest-path fuzz/Cargo.toml
```

Real fuzzing needs a nightly toolchain and `cargo-fuzz` (both only for this; Patina itself
builds on stable). From the repository root:

```sh
cargo +nightly fuzz list
cargo +nightly fuzz run config -- -max_total_time=60
cargo +nightly fuzz run terminal -- -dict=fuzz/dicts/terminal.dict -max_total_time=60
```

The session file loader reports every dropped entry on stderr; `-close_fd_mask=2` keeps
that quiet (it also hides the panic message: run the crash input again without it).

`fuzz/corpus/<target>` holds a few hand-written seeds (`*-seed`); inputs a run adds there
are not committed (see `.gitignore`). `Cargo.lock` here is Patina's plus the fuzzing
crates; CI starts from `../Cargo.lock` every time, so the fuzzed code uses the same
versions as the program.
- `settings_file`: the settings file of 3.0 over a schema with every kind (`crates/patina-settings`); reading never fails and stays within its limits, secrets are never read, what is written reads back without problems and writes the same text
- `ssh_config`: the text of an ssh configuration (`crates/patina-inventory`); every host passes the checks that keep it safe as an ssh argument, keys are unique valid ids, limits hold, quick connect and glob matching answer for the file's own words

## When a target finds a crash

CI fails and uploads the input as the artifact `fuzz-crash-<target>`. Then:

1. Reproduce: `cargo +nightly fuzz run <target> path/to/crash-…` (prints the panic).
   `cargo +nightly fuzz tmin <target> path/to/crash-…` makes it smaller.
2. Keep the input: put it into `fuzz/regressions/<target>/` (any file name). Every CI run
   executes these first, so the problem cannot come back unnoticed.
3. Fix it, with a unit test in the module of the parser that has the input as a byte
   string. Example: `FUZZ_INPUTS` and `fuzz_inputs_scan_the_same_in_any_two_pieces` in
   `src/osc133.rs`. For the `terminal` target leave out its first three bytes (they only
   set the grid size and how the stream is cut).
