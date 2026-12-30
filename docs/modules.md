# Modules and dock points

Every feature of Patina is a **module**. A module adds things to the window at fixed places, the
**dock points**. A module that is switched off adds nothing: it is gone from menus, the command
palette, the bars, the settings and the shortcuts. Its background work stops. Its data stays, so
switching it on again brings everything back.

Plugins are modules too (`plugin.<id>`). They appear on the same page and follow the same rules,
plus one more: a plugin gets a dock point only when you have granted it the right for it.

## Switch a module off

Open **Settings → Modules**. Every module is listed with its name, a short help, what it needs,
what it adds and a switch. The built-in modules come first, plugins follow.

- Turning a module off takes effect at once, with the window open. Its commands do not run any
  more (a shortcut of it reaches the program again, the command palette and the menus do not list
  it, a plugin or script that calls it is refused), its settings page section is gone and its
  background work stops (for example the clipboard history stops remembering copies). Its data and
  its settings values stay, so turning it on again brings everything back.
- A module that others need cannot go off alone. Before it goes, the page asks and names the
  modules that go with it ("Switching off “Clipboard history” also switches off: …"). A toast
  tells afterwards what was switched off.
- To switch a module on, the modules it needs must be on first. Patina never switches a module on
  by itself; it tells you which one to switch on ("Switch on first: …").
- A plugin shows which dock points it asked for and which it was refused.

### modules.toml

Your choice is kept in `modules.toml`, beside `config.toml`. It lists only the modules whose state
differs from what the module brings (built-in modules are on by default, plugins are off), so a
module that is new in a later version starts as it should.

```toml
version = 1

[modules]
"clipboard" = false
"plugin.alarm-list" = true
```

The file is not trusted. It may be at most 64 KiB and hold 512 entries. An entry with a bad id or
a value that is not `true` or `false` is dropped and counted in a start-up notice; a module named
twice is off. A file with bad syntax, of another `version` or with too many entries is not read at
all: it is renamed to `modules.toml.broken`, Patina starts with the defaults and says so. A module
that you switched on but whose needs are off stays off, with a notice. The file is written
atomically with mode 600. The line of a plugin that is not installed (yet) is kept.

## What a module adds

| Dock point | Right | What it is |
|---|---|---|
| Sidebar view | `dock.sidebar` | a view in the left or right dock |
| Pane type | `dock.pane` | a whole pane or tab, optionally with a terminal inside |
| Pane header item | `dock.pane.header` | field, badge, button or counter above a pane |
| Pane footer item | `dock.pane.footer` | the same below a pane |
| Mark | `dock.mark` | a coloured or dotted mark on terminal text, found by a pattern |
| Hover card | `dock.hover` | a card with text and buttons, shown over a mark |
| Context menu item | `dock.menu` | an entry in the pane context menu |
| Command and binding | `dock.command` | an entry in the palette, a shortcut |
| Top bar item | `dock.topbar` | an item in the head bar |
| Status bar item | `dock.statusbar` | an item in the bottom bar |
| Settings section | `dock.settings` | a page in the settings window |

Data channels and events are not dock points; they have rights of their own (`data.channel`,
`events.*`).

## Rules

A contribution that breaks one of these is refused when the module is added.

- **Ids** are ASCII (`a-z 0-9 . _ -`). A view, command, pane kind or settings section id starts
  with the module id (`files.tree` belongs to `files`, `plugin.alarm.open` to `plugin.alarm`). The
  other ids (bar items, marks, cards, menu entries) are local to the module and unique in it.
  Bar item ids are unique over all four bars.
- **Text** is always a message id of the module's own translation file, never display text.
- **Colours** are token names (`red`, `red_bg`, `text_muted`), never RGB.
- **`when`** expressions must parse.
- **Buttons and menu entries** name a command. They run no code; the command goes through the
  rights check of whoever runs it.
- **Limits** (per module): 16 views, 16 pane types, 64 bar items, 32 mark rules, 64 hover cards
  (16 lines and 4 buttons each), 32 menu entries, 256 commands, 256 bindings, 16 settings sections.

## Add a built-in module in 10 lines

A built-in module is a folder `src/modules/<name>/`:

1. `locales/en.ftl` and `locales/de.ftl`: `module-title`, `module-summary`, `module-adds`, then one
   `cmd-<command id with dashes>` per command and one `menu-<id>` per menu entry. Every message of
   the English file must be in the German one (a test checks it); the texts are Fluent.
2. `module.rs`: `pub(crate) const MODULE: Builtin = Builtin { id, needs, default_on, en, de,
   contributes, on_enable, on_disable, run };`.
3. `mod.rs`: `mod module; pub(super) use module::MODULE;` plus the module's code.
4. One line in `BUILTINS` and one `mod <name>;` in `src/modules/mod.rs`, and the id in
   `MODULES` (`src/commands_facts.rs`, it feeds the `module.<id>.enabled` context key).
5. `contributes()` returns the module's commands (`command(owner, id, right, when, repeats)`),
   default shortcuts (`binding(id, chord)`), menu entries, bar items, settings sections and rights.
   Ids must start with the module id; the registry refuses the module otherwise.
6. `run(app, id)` runs a command of the module that has no other handler; return `None` for any
   id that is not yours. `on_disable(app)` stops the background work and drops what only lives in
   memory; `on_enable(app)` starts it.
7. Anything that does work in the background asks `app.modules.is_enabled("<id>")` first.
8. Test: switch it off with `app.switch_module("<id>", false)` and check the palette
   (`palette_entries::build`), the shortcut (`key_command`), the menu (`module_entries`) and the
   settings schema; then on again. `src/modules/tests.rs` does this for `clipboard`.
9. The texts of the page come from the manifest; nothing else is needed for the Modules page.
10. Update the table below, the README and the changelog.

The `clipboard` module (`src/modules/clipboard/`) is the worked example (`preview` is the second): its command, shortcut,
pane-menu entry, capture and settings section live in its folder.

All built-in modules have moved. A command that only a menu runs (such as `ai.ask`) can stay a row of
`src/commands_table.rs` with the module as `owner`; the manifest picks it up from there, so the module
switches it off. To move a feature into its folder:

- Move its table rows into `contributes()`. A row among the first `ACTIONS` rows is a typed
  shortcut: also remove its `Action` variant, its `Action::ALL` entry and its handler arm in
  `main.rs`, and count `ACTIONS` down (`src/keymap/tests.rs` keeps the 2.x table that must still
  come out the same). Run the command from `Builtin.run` instead.
- Move the entry of the context menu into `menu:` (an entry that is a plain command, with its
  title as `menu-<id>`). Entries of the pane menu whose command is owned by a module that is off
  are hidden by the app.
- Move the settings rows into a manifest section of the module. The 2.x rows stay in the core
  table with the module as the section owner: the page is hidden while the module is off, the
  values stay in `settings.toml`.
- Move the code of the feature (`src/<feature>.rs`, `src/<feature>_app.rs`) into the folder with
  `git mv`, and fix the `mod` lines in `main.rs` and, for pure files, in `fuzz/src/lib.rs`.
- Make every background job check `is_enabled`, and stop what runs in `on_disable`.
- An entry of the core's context menus that belongs to the module but is no command of its own
  (such as "Add to case" in the block menu) is listed in `menu_entries_of` (`src/modules/mod.rs`):
  it is hidden while the module is off, also when it was off from the start.

A module's rights are in the catalogue of `patina-rights`; the module uses its own prefix. A
command names the right a plugin, script or the AI needs to run it (`right`); the user needs none.

## Built-in modules

The id prefixes are those of [Commands](commands.md). "Commands" are the ids in the command table
(`src/commands_table.rs`), "Settings" the sections of the settings window, "Rights" the prefixes of
the rights catalogue (see [Rights](rights.md)). `core` is the shell itself (tabs, panes, search,
editor, hosts, snippets, themes, the Modules page) and cannot be switched off.

| Module | Commands | Settings | Rights | State |
|---|---|---|---|---|
| `ai` | `ai.*` (`toggle`, `ask`, `log`, `docs`, `level`, `agent`) | AI assistant | `ai.chat`, `ai.agent.*` (the agent rights go with `agents`) | moved |
| `files` | `files.*` (`toggle`) | File browser | `fs.*`, `library.*` | moved |
| `case` | `case.*` (`evidence.toggle`, `evidence.logs`, `open`, `new`, `list`, `add.pane`, `add.note`, `add.bookmarks`, `check`, `export`) | Evidence log | `evidence.record` | moved |
| `secrets` | `secrets.*` (`details`) | Secrets | `secrets.*` | moved |
| `checks` | none (a timer, no command) | Connection checks | none of its own | moved |
| `soc` | `soc.*` (`timeline`, `triage`, `decode`, `iocs.find`, `iocs.block`, `iocs.copy`, `iocs.copy-defanged`) | SOC tools | `ioc.*` | moved |
| `relay` | `relay.*` (`share.pane`, `panel`, `stop`) | Remote access | `relay.*`, `remote.*`, `share.*`, `ssh.share` | moved |
| `broadcast` | `broadcast.*` (`menu`, `input.toggle`, `start.tab`, `start.group`, `stop`, `pick`, `click`, `result`, `copy-hosts`, `pane.toggle`) | Broadcast | none of its own | moved |
| `agents` | `agents.*` (none yet) | Coding agents | `ai.agent.*` | moved |
| `tunnels` | `tunnels.*` (`list`, `vpn`) | Tunnels, VPN | `tunnel.*`, `vpn.*` | moved |
| `blocks` | `blocks.*` (`copy-output`, `copy-command`, `copy-block`, `copy-markdown`, `copy-evidence`, `add-to-case`, `save-output`, `select-output`, `open-table`, `mark-compare`, `compare-marked`, `run-again`, `create-rule`, `ask-ai`) | Command blocks | `ai.chat` (for `ask-ai`) | moved |
| `filler` | `filler.*` (`insert`; needs `secrets`) | none | `secrets.read` | moved |
| `presentation` | `presentation.*` (`toggle`) | Presentation mode | none of its own | moved |
| `clipboard` | `clipboard.*` | Clipboard history | `clipboard.history` | moved |
| `preview` | `preview.*` (`open`, `selection`, `reload`, `find`, `copy`, `source`, `wrap`, `follow`) | File preview | none of its own | moved |

*Switchable* means the module is in the registry, owns its table rows and settings sections and
can be switched off on the Modules page. *Moved* means its code, texts and manifest live in its
folder. The agent that moves a module takes its prefixes from this table; two modules never own
the same prefix. `case`, `secrets`, `checks` and `filler` have moved too: the feature's code is in
`src/modules/<name>/` (the pure parts in `file/`, `evidence/`, `vault/`, `providers/`, `engine/`,
`profiles/`), its commands and default shortcuts are in its `module.rs` and no longer rows of the
command table, and its German texts of its own are tables in the folder (`de_*.rs`) beside the
Fluent files. Off, they stop as follows: `case` ends the running evidence logs (each log is finished
and kept), closes its cards, lets go of the open case and starts no automatic log, no clean-up of old
logs and no "Add to case" or "Copy block as evidence"; `secrets` locks the vault (key and values are
wiped, the file stays), locks the password managers, closes the socket for scripts and refuses a
request that still arrives, and drops an unlock that was on its way; `filler` drops its offer and
types nothing (it needs `secrets`, so it goes off first, and cannot come on while `secrets` is off);
`checks` ends the runs under way, drops the badges and cards and stops the timer. Their settings sections stay
rows of the core table with the module as owner: the page is gone while the module is off, the values
stay.

`preview` (the file preview pane, `src/modules/preview/`) is the second module that
has moved: its commands stay rows of the command table with the module as owner, its settings
section is owned by it, and its pane type is in its manifest. Switched off, its open previews are
dropped from memory and their panes show the placeholder of an unknown pane type.

`files`, `agents` and `ai` have moved as well (`src/modules/files/`, `src/modules/agents/`, `src/modules/ai/`).

- `files` owns the toggle command with its shortcut. Switched off, the panel closes in every window and drops its
  listing, its SFTP sessions and its running copies, and the folder-follow timer stops. The "Preview in pane" button
  needs `preview` on; the file browser works without it.
- `agents` has no command. Switched off, nothing is looked at, marked, listed in the palette or offered to resume:
  the detection forgets every agent, the waiting marks leave the tabs and the timer stops. The saved resume list stays.
- `ai` owns `ai.toggle` (shortcut), `ai.log`, `ai.docs` and `ai.agent`. Switched off, every request and every job
  stops (the AI gate refuses with the policy), the chat, the agent run, the documentation job and a running
  semantic search are cancelled and dropped, the panels close, and all AI entries leave the menus. The AI settings
  page and its levels on the Privacy page are gone. The semantic search and "Ask AI about this block" belong to
  other modules but go through the AI gate; they are hidden and refuse while `ai` is off. The history, the levels
  file and the keys stay.
- `ai.ask` and `ai.level` are entries of the context menu only. There is no menu-only flag for module commands, so
  they stay rows of the command table with `ai` as owner.

`relay` and `tunnels` have moved with their code (`src/modules/relay/`, `src/modules/tunnels/`): their
commands are in `contributes()`, their texts in their `locales/`, and the texts of the pages stay
`tr()` texts of the central tables for now. Two things are new for such a module:

- **Pages.** A settings page that is not a generated section (Remote access, Tunnels, VPN) belongs
  to a module (`Category::owner`). Switched off, its tab, its entry in the palette and its search
  hits are gone and a stale link to it is ignored; the open settings window follows the switch.
- **Menu entries with a state.** "Share pane…", "SSH tunnels…" and "VPN for this pane…" change their
  label with the state of the pane, so they stay entries of the core menu; they belong to the
  module through their command and are hidden with it.

What `relay` stops when it goes off, so that nothing listens and nothing stays connected: shares,
watched panes, offers and guest codes end (the emergency stop), the device sessions and all relay
connections close, the remote end of the window stops with its direct listeners, a pairing that
waits is dropped and the device key leaves the memory. The session service (it serves the kept
shells while no window is open) reads `modules.toml` and starts no remote end while `relay` is off.
The paired devices, `relays.toml` and the keys in the keyring stay. A relay administration job that
is already running ends by itself.

What `tunnels` stops: every ssh tunnel is asked to stop like its "Stop" button does (SIGTERM, SIGKILL
after the grace time), the list closes, and every pane in a VPN gets a plain shell again. `tunnels.toml`,
`vpn.toml` and the keys stay.

`broadcast` has moved: its code is `src/modules/broadcast/` (`ring.rs`, `app.rs`, `menu.rs`, `pick.rs`,
`save.rs`, `saved.rs`, `history.rs`, `filter.rs`), its ten commands are in its `module.rs`, and its texts are
its own Fluent files. `App::set_ring` is the only way into a broadcast and refuses while the module is off;
switching it off ends every running broadcast.

`blocks` has moved: its code (the header of a block, the state a pane keeps about its blocks, copy, save,
rerun) is `src/modules/blocks/`, its fourteen commands are in its `module.rs`, and its texts are its own Fluent files.
Switched off, the header of a block, the block menu, the entries for a block in the context menu, the
palette entries and the settings section are gone, and nothing acts on a block. The detection of the
blocks (`blocks.rs`) is the core's: done notices, the jump between prompts, the evidence log and the SOC
tools read the blocks whether the module is on or not, so they keep working. `soc.iocs.block` is the SOC module's.

`soc` has moved: the decoder, the IOC search and marks, the timeline and the triage sets live in
`src/modules/soc/`, its seven commands are in its `module.rs`, and its texts are its own Fluent files.
Switched off, it has no command, palette entry or settings section, the context menu has no "Decode
selection", "Find IOCs" or "Copy IOC", the terminal marks no indicator, and its cards close (a triage
set that runs is stopped with Ctrl+C first). The settings, the triage sets of the user and what the case
file already holds stay. "Copy IOC" and "Copy IOC defanged" are entries of the menu on a marked
indicator only; their `when` is `false`, so the palette does not offer them.

`presentation` has moved too: the command with its shortcut (`presentation.toggle`), the header button
with its menu and the settings rows live in `src/modules/presentation/`. The masking engine (`present.rs`,
`present_view.rs`, `present_app.rs`) is core security infrastructure and stays: it masks everything else
whether or not the module is on. Switching the module off while presentation mode is on ends the mode
explicitly (with a notice); nothing can switch the mode on while the module is off.

The texts of a module that has moved are Fluent messages. Code that has no `App` reads them with
`crate::modules::mt("<module>", "<id>")` (a `&'static str`), `mta` (text arguments) and `mtn` (a count that
picks the plural form); the central table `src/i18n/de_*.rs` no longer holds them. Inside a module the
helpers `t`, `ta` and `tn` of its `mod.rs` do the same for its own id. Words that several modules or the core use
("Cancel", "Delete", …) stay in the central table. A test checks that every id a module asks for is in both of its
Fluent files and that the two files have the same ids.

## Notes for the plugin wiring

A plugin module is added with `ModulesApp::registry_mut().add(manifest)` and its texts with
`catalog_mut()`; after that `App::modules_changed()` re-applies commands, shortcuts, menus and the
page. The choices in `modules.toml` are applied when the module is added (`apply_choices`). The
entries a module adds to the pane menu are sent to `Message::Module`, the same path as the
built-in ones.

## Mark patterns

A mark pattern is checked when it is registered and runs in a matcher that never backtracks, so
a bad pattern cannot slow the terminal down. The pattern is at most 256 bytes. At most 500 marks
are drawn on one screen.

Accepted:

- literal printable ASCII, `.`, and `\d \w \s \D \W \S \t`
- sets: `[abc]`, `[a-z0-9_]`, `[^...]`
- groups `(...)` and `(?:...)`, alternation `a|b`
- repetition `* + ?`, `{n}`, `{n,}`, `{n,m}` (numbers up to 64)
- a leading `(?i)` to ignore case
- escape a special character with `\` (`\.`, `\(`, ...)

Refused: back references, look-around, `\b`, `^` and `$`, lazy repetition, other flags, non-ASCII
text, a pattern that can match the empty string, nesting deeper than 8 and patterns that expand to
more than about 1000 states (`((a{64}){64}){64}`).

## The bars and your order

The head bar, pane header, pane footer and status bar show the items of the enabled modules.
In customise mode you drag items from the list into a bar, within a bar to reorder and out of a
bar to remove them.

- With no changes, a bar shows the items that are on by default, sorted by their `order`, then by
  module and id.
- Your order is stored. An item that is new to you and on by default is added at the end of its
  bar. An item you took out stays out.
- An item of a module that is switched off is not shown. It keeps its place in your order for
  when the module comes back.
- **Reset** drops your order and returns to the defaults.
- An item belongs to one bar and cannot be dragged into another.

The order is a JSON file (`"format": 1`). A damaged, too large or inconsistent file is refused
as a whole.
