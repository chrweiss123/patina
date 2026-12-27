# Presentation mode

Presentation mode is for screen sharing, demos and screenshots: while it is on, Patina masks
IP addresses, host names, user names, tokens and passwords, e-mail addresses and your own
patterns on the screen and in everything you copy.

## Switching it on and off

- the **eye button** in the header bar, left of the broadcast button,
- **Ctrl+Shift+Alt+P** (changeable under Settings → Shortcuts, `toggle_presentation`),
- the command palette: "Presentation mode on or off".

While the mode is on, the eye button is filled in green. That is the sign that the screen is
masked. A short notice confirms each switch. Every start of Patina begins with the mode off.

In a window too narrow for the eye button (about 680 pixels at 100 % interface size), the
button is left out while the mode is off. While the mode is on, it takes the place of the
search button, so the sign is always there.

## What is masked

Right click the eye button to choose what is masked. The same choices are under
Settings → Terminal → Presentation mode. By default everything is ticked.

| Choice | What is found |
|--------|---------------|
| IP addresses | IPv4 and IPv6 addresses |
| Host names | names with at least two dots (`db.example.com`), and the hosts Patina knows: from the prompts' `user@host`, the hosts panes were opened for or run ssh to, and the host lists (also by their first part, `db-live-1`) |
| User names | `user@…`, `/home/user`, `~user`, the users Patina knows from the prompts, ssh targets and host lists, and your local user name; never `root` |
| Tokens and passwords | `password=…`, `--token …`, `Authorization:` headers, `user:password@` in addresses, GitHub, GitLab, AWS, Slack, Google, Stripe, OpenAI/Anthropic and npm tokens, JWTs, password hashes, private keys (PEM blocks, also when the start of the key is scrolled above the screen) |
| E-mail addresses | `name@domain.tld` |
| Own patterns | the own patterns of the evidence log (Settings → Terminal → Evidence log), regular expressions, at most 16 |

The detection is the same as the redaction of the [evidence log](evidence-log.md). Patterns
that cannot be used (look-around, backreferences) are skipped and named in a notice. A line
that takes too long to search is masked whole.

Each masked character becomes `•` in its own cell. The text does not move, and the length of
a value still shows. Blanks inside a find stay blank. A wide character (CJK, emoji) gets one
`•` in its two cells.

Masked places on the screen:

- the text of every terminal pane, also the scrollback and full-screen programs;
- the `user@host` in the pane header, the title of the connection bar, the tab titles (in
  the tab strip and the command palette) and the window title. Task bars and the pickers of
  screen sharing tools show the window title.

Masked copies (a notice says that the copy is masked):

- Copy, Select all, a mouse selection (primary selection, and the clipboard with
  copy-on-select);
- a command block's "Copy command", "Copy output", "Select output", "Copy command and output"
  and "Copy as Markdown";
- "Copy as Markdown" of a selection and "Copy block as evidence";
- copied host names (tab menu, broadcast menu, a click on `user@host` in the pane header);
- the comparison report of broadcast outputs.

## Limits

- **Masking is display-only.** The programs in the panes, the shell, the evidence log,
  recordings, saved scrollback and saved block output still have the real text. Saving to a
  file is not masked: it is not a display.
- Plugins that read the screen or the selection get the real text.
- Patina's other windows and cards are not masked: the host picker, the host lists in the
  settings, the broadcast menu and selection, the search in all panes, the evidence log
  viewer, notifications, the rule editor and the card that shows a link or host under the
  pointer while Ctrl is held. Close them before you share your screen.
- Images that programs show in the terminal (sixel, kitty) are not masked.
- Names you give panes yourself are shown as typed.
- Detection is pattern-based. It can miss a secret in an unusual shape (a password without
  `password=` in front of it) and can mask harmless text (a file name like `a.b.cd`). Check
  your screen before you share it.
- Screenshots and screen sharing of other applications are not affected.
- A long line is searched across the rows it wraps over. A line longer than 256 rows is
  searched in parts.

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

See [Configuration](configuration.md). Whether the mode is on is not saved.
