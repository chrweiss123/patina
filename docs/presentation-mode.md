# Presentation mode

Presentation mode is for screen sharing, demos and screenshots: while it is on, Patina masks
IP addresses, host names, user names, tokens and passwords, e-mail addresses and your own
patterns on the screen (the terminal and every card, panel, list, menu and notice of Patina)
and in everything you copy.

## Switching it on and off

- the **eye button** in the head bar (by default left of the broadcast button; you can move it in
  [customise mode](customize.md)),
- **Ctrl+Shift+Alt+P** (`presentation.toggle`),
- the command palette: "Presentation mode on or off".

While the mode is on, the eye button is filled in the accent colour: the sign that the screen
is masked. A short notice confirms each switch; switching it on closes an open command palette (its
list was built before the masking). Every start of Patina begins with the mode off.
In a window too narrow for the eye button, it is left out while the mode is off; while the mode
is on, it takes the place of the search button, so the sign is always there.

## What is masked

Right click the eye button to choose what is masked. The same choices are under
Settings → Security & privacy → Presentation mode. By default everything is ticked.

| Choice | What is found |
|--------|---------------|
| IP addresses | IPv4 and IPv6 addresses |
| Host names | names with at least two dots (`db.example.com`), and the hosts Patina knows: from the prompts' `user@host`, the hosts panes were opened for or run ssh to, the host lists, the aliases in `~/.ssh/config`, the hosts of the inventory (typed-in hosts, Teleport, modules) that the host picker and the host cockpit loaded, the SSH tunnels, the workspaces, the names of paired devices and the hosts of their kept shells, the hosts of the evidence logs listed, the open case file and the case files and evidence logs of search results (also by their first part, `db-live-1`) |
| User names | `user@…`, `/home/user`, `~user`, the users Patina knows from the prompts, ssh targets, host lists, `~/.ssh/config`, tunnels, workspaces, evidence logs, the open case file and the sources of search results, and your local user name; never `root` |
| Tokens and passwords | `password=…`, `--token …`, `Authorization:` headers, `user:password@` in addresses, GitHub, GitLab, AWS, Slack, Google, Stripe, OpenAI/Anthropic and npm tokens, JWTs, password hashes, private keys (PEM blocks, also when the start of the key is scrolled above the screen) |
| E-mail addresses | `name@domain.tld` |
| Own patterns | the own patterns of the evidence log (Settings → Terminal → Evidence log), regular expressions, at most 16 |

While the [vault](secrets.md#masking-of-values) is unlocked, every exact occurrence of one of
its values is masked too, whatever is ticked (values shorter than 4 characters are not looked
for), and the users and hosts of its entries count as known names. The same holds for a value
Patina read from the system keyring, a KeePass file or Bitwarden since (for a script or the
password filler); the vault's lock ends it.

The detection is the same as the redaction of the [evidence log](evidence-log.md). Patterns
that cannot be used (look-around, backreferences) are skipped and named in a notice. A line
that takes too long to search is masked whole.

Each masked character becomes `•` in its own cell. The text does not move, and the length of
a value still shows. Blanks inside a find stay blank. A wide character (CJK, emoji) gets one
`•` in its two cells.

Masked places on the screen:

- the text of every terminal pane, also the scrollback and full-screen programs;
- every text of Patina's own interface: cards, lists and dialogs (the host picker with the
  kept shells of paired devices, the job overview, the case file card, the evidence logs, the
  table view, the command palette, the settings, …), every sidebar (runbooks, host cockpit,
  file browser, AI assistant and agent, semantic search, plugin sidebars, remote access),
  menus, pane headers (names, `user@host`, notes), bars, the input line, notices and banners.
  A pairing code is hidden;
- images: pictures programs show in the terminal (kitty graphics, Sixel) and the image
  preview of the file browser show as a box "Image hidden (presentation mode)";
- the tab titles, the window title (task bars and the pickers of screen sharing tools show
  it), the link and host pills over the terminal, the label of a pane being dragged, and the
  desktop notification of a finished command.
- the [host note editor](hosts.md#the-note-editor) (host name and text), the system state on the
  host card, and the tooltip with the whole address in the password table.

Input fields: a field whose value holds something to mask shows its whole value as dots.
Typing, deleting and pasting still work; copying out of the field does not. Multi-line
editors (the input editor, the "Open hosts" list, text areas in the settings) cannot show
dots, so they draw what is masked invisible; the cursor and editing are unchanged.

Masked copies (a notice says that the copy is masked):

- Copy, Select all, a mouse selection (primary selection, and the clipboard with
  copy-on-select);
- a command block's "Copy command", "Copy output", "Select output", "Copy command and output"
  and "Copy as Markdown";
- "Copy as Markdown" of a selection and "Copy block as evidence";
- copied host names (tab menu, broadcast menu, a click on `user@host` in the pane header);
- the comparison report of broadcast outputs;
- Copy and Cut in the input editor (Cut still takes the real text out of the field).

## Limits

- **Masking is display-only.** The programs in the panes, the shell, the evidence log,
  recordings, saved scrollback and saved block output still have the real text. Saving to a
  file is not masked: it is not a display.
- Plugins that read a pane or its selection (`pane.read`, `pane.selection`) get the real text,
  except for the values of the vault and of the password managers (`[SECRET]`). The names in the
  events they receive are masked, and marks decided in code and run-time hover cards are not
  run while the mode is on.
- Short host and user names are only found when Patina knows them (see the table above). A
  name it does not know and that has fewer than two dots (`bastion`, typed into a note or
  shown by a program) is shown.
- Where Patina shortens a long text to a fixed length (a row of a list, a search result's
  excerpt), a value cut at that edge may no longer be recognised; its visible part shows.
- Dialogs of the desktop (the file chooser) and other applications are not affected.
- Detection is pattern-based. It can miss a secret in an unusual shape (a password without
  `password=` in front of it) and can mask harmless text (a file name like `a.b.cd`, or a
  word of a menu that equals a known host name). Check your screen before you share it.
- Screenshots and screen sharing of other applications are not affected.
- A long line is searched across the rows it wraps over. A line longer than 256 rows is
  searched in parts.

## As a module

Presentation mode is the module `presentation` ([Modules](modules.md)). The module owns the
command, the shortcut, the eye button with its menu and the settings page; the masking itself is
part of Patina and works whether or not the module is on. Switched off, the module is gone from the
menus, the palette, the shortcuts, the settings and the head bar (the eye button and its room),
and nothing can switch the mode on. **Switching the module off while the mode is on ends the mode**
at once, and a notice says so: the masking is never left running without its switch, and it is never
dropped without a word. The mode is not saved, so switching the module on again does not bring it
back. The choice of what is masked stays.

## Security notes

Presentation mode protects against accidental disclosure on a shared screen. It is not
access control: anyone who can type into the pane, scroll the logs or read the files still
sees everything. The mode never changes what is sent to the terminal or stored. What is
masked is never logged.

## Settings

```toml
[presentation]
mask = ["ip", "host", "user", "secret", "email", "custom"]
```

The value is kept in `settings.toml` (see [Configuration](configuration.md)). Whether the mode is on is not saved.
