# Input editor

The input editor is a text field for the command line below the terminal of a
pane: click into it, select with the mouse, write several lines (Shift+Enter),
take suggestions from the commands you sent before. The shell still runs
everything: Enter hands the text to it, exactly as if you had typed or pasted
it. It is off by default.

## Turning it on

- **One pane**: Ctrl+Shift+J (`toggle_editor`), "Turn on the input editor" in
  the pane's context menu, or "Toggle input editor" in the
  [command palette](command-palette.md). The pane keeps it until you switch it
  off again or close the pane; it is not saved in the session.
- **New panes**: Settings → Terminal → Input editor → "Use the input editor in
  new panes" (`[editor] enabled`). Changing the setting switches every open
  pane to the new value.
- The consoles of [SSH tunnels](tunnels.md) never get one.

## When it takes the keys

Only while the shell waits at a prompt Patina recognises: one the
[shell integration](command-blocks.md) marked, or a `user@host` prompt
([user@host in the prompt](user-host.md) must be on), and the shell's own
command line is empty. Then the field has the keys and a verdigris `❯` in
front of it (copper on a [live host](live-hosts.md)).

Otherwise the field is dimmed, keeps its text, and every key goes to the
program as without the editor. Its placeholder says why:

| State | What it means |
|---|---|
| Waiting for the shell prompt | A command runs, or the prompt is not recognised. |
| Password prompt | The program reads with echo off, or the line asks for a password, passphrase, PIN or secret. Keys go straight to the program and are never kept. |
| Normal input | You pressed Esc (see below). |
| The shell's command line has text | Something was typed into the shell itself; the field waits until it is sent or cleared. |

In full-screen programs (vim, less, htop, mc) the bar is hidden and the
program gets the whole pane; it comes back at the next prompt.

**Esc** gives you normal input for a moment: the keys go to the shell (its
own completion, Ctrl+R, vi mode). The editor comes back at the next prompt, or
at once with Esc while the shell's line is empty.

## Keys

| Key | In the field |
|---|---|
| Enter | Send the text, then Enter (an empty field sends Enter alone) |
| Shift+Enter | New line |
| Tab | Take the grey suggestion; without one: hand the line to the shell's completion (normal input until the next prompt; single lines only) |
| → | At the end of the text: take the grey suggestion |
| ↑ / ↓ | On the first / last line: previous / next command of this host |
| Ctrl+R | List of suggestions (again: next entry) |
| Esc | Normal input for a moment; with the list open: close it |
| Ctrl+C | Clear the field; in an empty field: Ctrl+C to the program |
| Ctrl+D | In an empty field: to the program (end of input, leaves ssh); else delete the character |
| Ctrl+L | To the program (clear the screen) |
| Ctrl+A / Ctrl+E | Start / end of the line |
| Ctrl+U / Ctrl+K / Ctrl+W | Delete to the start / to the end of the line, the word to the left |
| Ctrl+V, Ctrl+Shift+V | Paste into the field |

Your shortcuts keep working while you edit (new tab, focus moves, palette,
...); copy, paste, select all and the word shortcuts work on the field. Other
Ctrl and Alt keys do nothing while the field has the keys: they are never
typed into the shell behind it.

## Suggestions and the input history

- **Grey after the cursor**: the newest command of this host that starts with
  what you typed, else a snippet without placeholders. Tab or → takes it.
  Switch it off with "Show suggestions while typing".
- **Ctrl+R** lists the commands of this host and the snippets that fit the
  pane, matched loosely as you type. ↑/↓ or Ctrl+R choose, Enter or Tab takes
  the entry into the field (a snippet with placeholders asks for its values
  first), Esc closes. Nothing is sent before Enter, also not a snippet with
  "Send Enter".
- **↑/↓** go through the commands of this host that start with the text you
  typed before the first ↑; past the newest you get that text back.
- **The host**: the host Patina connected the pane to, an ssh or tsh running in
  it, or the host its prompt shows; else this computer. A best guess: after
  `su` or a further `ssh` inside the pane the commands still count for the
  host guessed at the prompt.
- **The history** keeps the commands sent with the editor, per host (at most
  1000 by default; "Commands kept per host", 10 to 10000). A command sent
  again moves to the front. Kept on disk in `input-history.json` in Patina's
  state folder (`$XDG_STATE_HOME/patina`, by default `~/.local/state/patina`;
  file mode 600, folder 700), "this session only" or off (Settings → Terminal →
  Input editor, `[editor] history`). Switching to "this session only" or off
  deletes the file.
- **Never kept**: input at password prompts, lines that start with a space
  (as with bash's `ignorespace`: start a command with a space when it carries
  a token; in a text of several lines any such line keeps the whole text out,
  an indented loop too), commands with control characters, and anything held back by the
  live host question and cancelled.
- **Delete** the history of one host or all of it in the settings (asks first),
  or the focused pane's host with "Delete the input history of this host" in
  the palette. The history is not part of [Export and import](export-import.md).
- An administrator can keep it off the disk or switch it off
  ([System policy](policy.md#input-editor)).

## Colours, brackets and the live hint

The text is coloured like a shell line: commands, options, strings, variables,
operators and comments. The bracket or quote that pairs with the one at the
cursor is shown in the accent colour; a quote or bracket left open is marked, with a pill
"Unclosed quote" or "Unclosed bracket". Patina never inserts closing brackets
or quotes.

On a [live host](live-hosts.md), when the text matches one of your dangerous
commands, a red pill "Live: asks before …" says so before you press Enter
(the tooltip names the hosts). It is a hint only: the confirmation itself
comes at Enter, as for typed commands.

## Broadcast, live hosts, pastes

What the editor sends takes the path of every typed key:

- With [broadcast](broadcast.md) on it goes to every participating pane (each
  gets it in its own terminal mode); text with line breaks for several panes
  asks first ("Send 2 lines to 3 panes?").
- On live hosts a dangerous command asks first, checked with the editor's own
  text. Cancel keeps the text in the field.
- Pastes go into the field, cleaned like every paste (control characters
  removed; with "Clean up pasted text" also the typographic characters).
  Nothing runs before Enter.
- [Snippets](snippets.md) and "Run again" of a [command block](command-blocks.md)
  fill the field; a snippet with "Send Enter" is sent from there, with the
  same checks, and asks first when it would reach several panes. Rules and plugins keep writing to the shell directly.
- Text with several lines goes as one bracketed paste when the shell asked for
  it, else line by line, then one Enter.

## Limits

- Prompts Patina does not recognise keep the editor waiting: switch on the
  shell integration (local bash, zsh, fish) or the user@host highlight
  (ssh hosts with a `user@host` prompt).
- After an unclosed quote or a trailing backslash the shell shows a
  continuation prompt, which is no recognised prompt: finish the line in the
  shell (Esc), or Ctrl+C.
- The password detection on the far side of ssh reads the prompt text; an
  unusual password prompt is not recognised. A command typed with a secret in
  clear as an argument is kept like any command: start it with a space.
- The host of the history is a best guess from the prompt: after `su` or a
  further `ssh` inside a pane, commands may land in another host's history.
- The bar takes a few rows from the terminal while the editor is on.
- Grey suggestions are taken whole; word by word is not offered.
