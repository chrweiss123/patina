<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/patina-logo-horizontal-on-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo/patina-logo-horizontal-on-light.svg">
    <img alt="Patina" src="assets/logo/patina-logo-horizontal-on-light.svg" height="96">
  </picture>
</h1>

Patina is a lean terminal for Linux with Terminator-style split panes.
Native Wayland, X11 as fallback. Built with Rust, [iced](https://iced.rs)
(wgpu) and [alacritty_terminal](https://crates.io/crates/alacritty_terminal).

- Tabs and split panes, broadcast to chosen panes across tabs and windows with
  an [output comparison](#comparing-the-outputs), saved host lists, a host
  quick picker and a safety net for dangerous commands on live hosts
- [Colour schemes](#colour-schemes) (seven built in, your own as small TOML files),
  bundled fonts (Inter, JetBrains Mono, DejaVu Sans Mono), adjustable interface size
- [Command blocks](#command-blocks) with shell integration,
  [bookmarks](#bookmarks-and-the-scrollback), a shortcut overview, a
  [command palette](#command-palette), [profiles](#profiles),
  [snippets](#snippets), [saved layouts](#saved-layouts) and
  [export and import](#export-and-import) of your setup
- Mouse support for programs, safe [links](#mouse), maximise and move panes,
  [notifications](#notifications) for long commands, [recording](#recording-output)
- Several [windows](#windows), a [dropdown window](#one-patina-dropdown-window),
  search in all panes, [images](#images) (kitty graphics, Sixel),
  [transparency](#transparency), a [performance meter](#performance-meter),
  [extras](#extras) and sandboxed [plugins](#plugins)
- Usable [with the keyboard](#keyboard-operation), in English and German,
  no telemetry (see [Security](#security))

## Installation

Packages are available under [Releases](https://github.com/chrweiss123/patina/releases)
(x86_64). They run on Ubuntu 22.04+, Debian 12+, current Fedora,
AlmaLinux 9+, Arch and CachyOS.

| System                    | Command                                                    |
|---------------------------|------------------------------------------------------------|
| Ubuntu, Debian            | `sudo apt install ./patina_<version>_amd64.deb`            |
| Fedora, AlmaLinux, RHEL   | `sudo dnf install ./patina-<version>-1.x86_64.rpm`         |
| Arch, CachyOS             | `sudo pacman -U ./patina-<version>-1-x86_64.pkg.tar.zst`   |
| Arch, CachyOS (AUR)       | `yay -S patina-bin`                                        |
| Anywhere (AppImage)       | `chmod +x Patina-<version>-x86_64.AppImage`, then run it   |

Or set up the [package repositories](#package-repositories): apt, dnf or pacman
then install and update Patina with the rest of the system.

After installation, start Patina from the application menu or with `patina`.
A graphics driver (Vulkan or OpenGL) and Wayland or X11 must be present.

| Command line | Effect |
|---|---|
| `patina` | Open a window (in the running Patina, if there is one) |
| `patina --toggle` | Show or hide the [dropdown window](#one-patina-dropdown-window) |
| `patina --new-instance` | Start a Patina of its own |
| `patina --no-plugins` | Start a Patina of its own without [plugins](#plugins) (safe mode) |
| `patina --check-plugin <file>` | Check a plugin file and print a report; installs nothing |
| `patina --check-policy [file]` | Check the [system policy](#system-policy-administrators) (or a draft file) and print what applies |
| `patina --version`, `--help` | Print the version or the help |

### Arch Linux and CachyOS

Download `patina-<version>-1-x86_64.pkg.tar.zst` and its `.minisig` from the
release, verify it (below), then run
`sudo pacman -U ./patina-<version>-1-x86_64.pkg.tar.zst`. Patina then updates
itself: after checking the signature it has the installed `patina` check the
package again as root and install it with `pacman -U` (system password prompt). CachyOS uses the same package. The package is signed with
minisign, not with a pacman key: if you set `LocalFileSigLevel = Required` in
`/etc/pacman.conf`, pacman refuses it; use the AUR package or the
[repository](#package-repositories) (signed for pacman) then.

Alternatively install `patina-bin` from the AUR; your AUR helper updates it,
Patina only shows a notice. The two packages conflict: use one of them.

### Package repositories

Repositories for apt, dnf and pacman on GitHub Pages hold the packages of the
last three releases (pacman's lists the newest). They are signed with a key of
their own, [`packaging/repo/patina-repo.asc`](packaging/repo/patina-repo.asc),
also at <https://chrweiss123.github.io/patina/patina-repo.asc>, fingerprint:

```
D884 3B9E 5895 67E2 3020  68E2 AE6B 3F46 16BB 163A
```

Ubuntu 22.04+, Debian 12+ (`curl` may need installing first):

```bash
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://chrweiss123.github.io/patina/patina-repo.asc | sudo tee /etc/apt/keyrings/patina.asc >/dev/null
sudo tee /etc/apt/sources.list.d/patina.sources >/dev/null <<'EOF'
Types: deb
URIs: https://chrweiss123.github.io/patina/apt
Suites: stable
Components: main
Architectures: amd64
Signed-By: /etc/apt/keyrings/patina.asc
EOF
sudo apt update && sudo apt install patina
```

`gpg --show-keys /etc/apt/keyrings/patina.asc` shows the fingerprint; apt trusts
the key for this source only.

Fedora, AlmaLinux 9+, RHEL (dnf asks to import the key and shows its
fingerprint: compare it):

```bash
sudo tee /etc/yum.repos.d/patina.repo >/dev/null <<'EOF'
[patina]
name=Patina
baseurl=https://chrweiss123.github.io/patina/rpm
enabled=1
gpgcheck=1
repo_gpgcheck=1
gpgkey=https://chrweiss123.github.io/patina/patina-repo.asc
metadata_expire=1d
EOF
sudo dnf install patina
```

Arch Linux, CachyOS (pacman trusts a locally signed key for every repository):

```bash
curl -fsSLO https://chrweiss123.github.io/patina/patina-repo.asc
sudo pacman-key --add patina-repo.asc
sudo pacman-key --lsign-key D8843B9E589567E2302068E2AE6B3F4616BB163A
printf '\n[patina]\nSigLevel = Required\nServer = https://chrweiss123.github.io/patina/arch/$arch\n' \
  | sudo tee -a /etc/pacman.conf >/dev/null
sudo pacman -Syu patina
```

The package `patina` conflicts with the AUR's `patina-bin`: pacman offers to
remove it. Installed from a repository, Patina only shows a notice when a new
version is out (see [Updates](#updates)). The rpm packages there are signed with
the repository key, so they differ from the release files and their `.minisig`.

### Verifying signatures

Every file has a signature (`.minisig`). Verify with [minisign](https://jedisct1.github.io/minisign/):

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

## Updates

On startup and every 24 hours after that (unless turned off in the settings), Patina asks GitHub whether a newer
version exists and shows a notice. Nothing is downloaded until you click
"Update now". Only packages carrying a valid signature from the key built into
Patina are installed. Running shells stay open; the new version takes effect
after a restart.

| Installation | Update                                                        |
|--------------|---------------------------------------------------------------|
| .deb         | `apt install` as root (system password prompt)                |
| .rpm         | `dnf install` as root (system password prompt)                |
| AppImage     | The file is replaced                                          |
| .pkg.tar.zst (Arch, CachyOS) | `pacman -U` as root (system password prompt)  |
| Arch (AUR)   | Notice only, update with your AUR helper                      |
| From the [Patina repository](#package-repositories) (apt, dnf, pacman) | Notice only, update with your package manager |

For the .deb, .rpm and Arch package the password prompt asks to run
`/usr/bin/patina`: as root it reads the downloaded package once, checks its
signature, release and format again and installs exactly that copy from a fresh
folder owned by root.

Disable with the setting "Check for updates automatically" (Settings, General)
or with `PATINA_NO_UPDATE=1`.
"Check for updates now" (Settings, General) checks once at any time, also with
the setting off (not with `PATINA_NO_UPDATE=1`), and shows the result right
there. Besides requests of plugins to servers you approved (see
[Plugins](#plugins)), this is Patina's only network connection; there is no
telemetry.

### What's new

After an update Patina shows a card once with the changes since the version you
used before (Esc or Enter closes it, the arrow keys, Page Up/Down, Home and End
scroll). Open it again any time from the command palette ("What's new"); it then
shows the current and the previous release. The notes are the built-in
[`CHANGELOG.md`](CHANGELOG.md) (English only; nothing is fetched from the
network). The version it was last shown for is kept in `last-seen-version` in the
state folder (`$XDG_STATE_HOME/patina`, mode 600). A first start shows nothing,
since nothing is new.

## Building

Requires Rust 1.90 or newer (`rust-version` in `Cargo.toml`; CI builds with
1.93) and a C compiler (for `ring`). Graphics and window libraries are only
loaded at runtime. Distributions often ship an older Rust (Debian 13: 1.85,
Ubuntu 24.04: 1.75), so install it with [rustup](https://rustup.rs) (or your
distribution's `rustup` package):

```bash
sudo apt install gcc curl
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
cargo build --release
cargo run --release
```

On slow machines, `cargo build -j 2` limits the load. The shell from `$SHELL`
is started.

Tests: `cargo test -- --test-threads=1`. The stress tests in `src/stress` (the
whole app without a window, fed with large and hostile output, many tabs,
windows, images and plugins; they fail on leaks, panics and time limits) are
skipped there; CI runs them with
`cargo test --profile stress stress:: -- --ignored --test-threads=1`.
`PATINA_STRESS_SCALE=0.05` makes them small enough for a debug build.
`ci/perf.py` compares the start time, idle CPU, output speed and memory of
Patina binaries in a headless sway (`python3 ci/perf.py --binary
branch=target/release/patina --binary old=/usr/bin/patina --gate old`; it uses
only temporary folders). The CI job "Coverage" runs the tests with
`cargo llvm-cov` and lists the coverage of the critical files against their
floors in `.github/coverage-floors.txt`.

## Keyboard shortcuts

Defaults; all of them can be changed (see [Settings](#settings)).

| Shortcut                | Action                                         | Id              |
|-------------------------|------------------------------------------------|-----------------|
| Ctrl+Shift+T            | New tab (default [profile](#profiles))         | `new_tab`       |
| Ctrl+Shift+M            | New [window](#windows)                         | `new_window`    |
| Ctrl+PageDown           | Next tab                                       | `next_tab`      |
| Ctrl+PageUp             | Previous tab                                   | `prev_tab`      |
| Ctrl+Shift+PageUp       | Move tab left                                  | `move_tab_left` |
| Ctrl+Shift+PageDown     | Move tab right                                 | `move_tab_right`|
| Ctrl+F2                 | Rename tab                                     | `rename_tab`    |
| Ctrl+F4                 | Close tab                                      | `close_tab`     |
| Ctrl+Shift+O            | Split pane below                               | `split_below`   |
| Ctrl+Shift+E            | Split pane to the right                        | `split_beside`  |
| Ctrl+Shift+W            | Close pane (the last one: tab, then window)    | `close_pane`    |
| Ctrl+Shift+X            | Maximise the pane / bring the others back      | `maximize_pane` |
| Alt+Left / Right / Up / Down | Focus neighboring pane                    | `focus_left`, `focus_right`, `focus_up`, `focus_down` |
| Ctrl+Shift+Alt+Left / Right / Up / Down | Move the pane one place that way (swaps with its neighbour) | `move_pane_left`, `move_pane_right`, `move_pane_up`, `move_pane_down` |
| Ctrl+Shift+C            | Copy selection                                 | `copy`          |
| Ctrl+Shift+V            | Paste                                          | `paste`         |
| Ctrl+Shift+A            | Select all (including scrollback)              | `select_all`    |
| Ctrl+Shift+F            | Search bar (also: context menu, magnifier button) | `search`     |
| Ctrl+Shift+G            | Search in all panes of all windows             | `search_all_panes` |
| Ctrl+Shift+Up / Down    | Jump to the previous / next prompt (needs [command blocks](#command-blocks)) | `prev_prompt`, `next_prompt` |
| Shift+Alt+Up / Down     | Jump to the previous / next failed command     | `prev_failed_prompt`, `next_failed_prompt` |
| Ctrl+Shift+K            | Set or remove a [bookmark](#bookmarks-and-the-scrollback) | `toggle_bookmark` |
| Alt+PageUp / PageDown   | Jump to the previous / next bookmark           | `prev_bookmark`, `next_bookmark` |
| Ctrl+Backspace          | Delete the word to the left                    | `delete_word_left` |
| Ctrl+Delete             | Delete the word to the right                   | `delete_word_right` |
| Ctrl+Left / Right       | Move one word left / right                     | `word_left`, `word_right` |
| Ctrl+Plus               | Zoom in                                        | `zoom_in`       |
| Ctrl+Minus              | Zoom out                                       | `zoom_out`      |
| Ctrl+0                  | Reset zoom                                     | `zoom_reset`    |
| Ctrl+Shift+R            | Rename pane                                    | `rename_pane`   |
| Ctrl+Comma              | Open settings                                  | `open_settings` |
| Ctrl+Shift+L            | Open a host list (paste host names)            | `open_host_list` |
| Ctrl+Shift+H            | Connect to host (quick picker)                 | `connect_to_host` |
| Ctrl+Shift+P            | Command palette                                | `command_palette` |
| Ctrl+Shift+B            | Open the broadcast menu (Enter: start / stop)  | `toggle_broadcast` |
| Ctrl+Shift+I            | Toggle the broadcast input line                | `broadcast_input` |
| Ctrl+Shift+N            | Put the keyboard focus on the notice / crash / update bar | `focus_bars` |
| Ctrl+Shift+S            | Snippets (also: context menu "Snippets…")       | `open_snippets` |
| Shift+F10 (also: Menu key) | Context menu at the text cursor             | `context_menu`  |
| Ctrl+Shift+Alt+T        | Reopen the last closed tab or pane             | `reopen_closed` |
| F1 (also: Ctrl+Shift+?) | Shortcut overview                              | `show_shortcuts` |
| Ctrl+Shift+Z            | Pause or resume automatic [rules](#rules) (only while they are on) | `pause_automatic` |

**F1** or **Ctrl+Shift+?** opens a searchable overview of all shortcuts, your
own and removed ones included, and of the fixed keys; search by name or by key
("ctrl+shift+k"), Enter runs the action. In full-screen programs (mc, htop,
vim) F1 stays with the program; Ctrl+Shift+? always opens the overview.
**Ctrl+Shift+Alt+T** brings back the last tab or pane you closed (folder or ssh
host, name, colour; host panes come back disconnected), the palette lists the
last 10. The list is kept in memory only.

The word shortcuts send the readline sequences ESC DEL, ESC d, ESC b and
ESC f to the shell. In full-screen programs (vim, less, ...) the keys keep
their normal terminal encoding. Shift+F10 never reaches programs; if one needs
it (mc), move the context menu to another key or remove its shortcut in the
settings (Keyboard shortcuts: Backspace while the new keys are awaited), or set
`context_menu = ""` in `[keys]`. The same works for every shortcut.

Search bar: Enter / Shift+Enter jump to the next / previous match, Alt+C
toggles case sensitivity, Esc closes it. Ctrl+F without Shift stays with the
shell (cursor forward), like every Ctrl+letter. Zoom changes the font size and
is saved. In the rename field, Enter applies the name (empty clears it) and Esc
cancels.

Search in all panes (Ctrl+Shift+G or the command palette) searches the
scrollback of every pane in every window, the hidden dropdown window included,
from 2 characters on. The matches are listed by pane with their line; Enter
goes there (window, tab, pane) and opens that pane's search bar on the match.
Alt+C toggles case sensitivity. At most 500 matches per pane and 2000 in all
are listed. On Wayland, a match in another window makes that window ask for
attention instead of taking the focus.

### Mouse

- Drag selects (double click: word, triple click: line). The selection goes
  into the primary selection; middle click pastes it.
- A click focuses a pane. Dividers between panes can be dragged.
  Drag a pane by its name pill to move it: drop it on the left, right, top or
  bottom quarter of another pane to place it beside that pane, or on the middle
  to swap the two. Esc cancels. Only named panes show the pill (Ctrl+Shift+R),
  and it only moves panes within their tab. Ctrl+Shift+X (or the command
  palette) shows one pane alone in its tab: the others keep running (and stay in
  a broadcast) but are hidden, with a "maximised" pill (click it to restore).
  Moving the focus, closing the pane or splitting brings the layout back; it is
  not saved. The mouse
  wheel scrolls the history.
- Right click (or Shift+F10, the Menu key) opens the context menu (copy,
  paste, select all, search, split, rename pane, close pane, open host list,
  snippets, settings, save or open the scrollback, a bookmark on the clicked
  line; while broadcasting also exclude / include the pane, and
  with a recording option, see [Recording output](#recording-output)).
- Programs that ask for the mouse (vim with `mouse=a`, htop, mc, less, tmux, …)
  get clicks, drags, motion and the wheel, also sideways (xterm modes
  1000/1002/1003 with the 1005/1006 encodings); a click into another pane also
  focuses it. **Hold Shift to bypass this**: selecting, middle-click paste, scrolling the history
  and the context menu (Shift+right click) then work as usual. The terminal
  also keeps the mouse while the view is scrolled back and in a pane whose
  process has ended. The application keypad (DECKPAM) and focus reports
  (mode 1004) are supported as well.
- Ctrl+click on an `http`/`https` address opens it in the browser; holding Ctrl over it
  shows its real target at the bottom edge of the pane. An address with a user name in
  front of the host or with a non-ASCII host asks first, as program links do. Hidden text
  (SGR 8) ends an address, so what opens is what is shown.
- Links that programs send (OSC 8, e.g. `ls --hyperlink`, `gcc`, `ripgrep`) are underlined
  subtly. Hover one to see its real target at the bottom edge of the pane (long
  addresses shortened in the path, never in the host; non-ASCII host names in punycode) and the whole link
  underlined; Ctrl+click opens it. Only `http` and `https` targets that pass the same check
  as plain addresses count; everything else (`file:`, `javascript:`, `ssh:`, …) is plain
  text. Patina asks first ("Open anyway?", Cancel is the default) if anything in the link
  text (any word, such as "Log in at paypal.com", also with punctuation around it or cut
  into several links, an IP address or an `[IPv6]` literal; text glued to the link counts,
  hidden text does not) looks like an address of another host than the target,
  if the target host has non-ASCII characters (or `%` escapes), or if the target has a user
  name in front of the host (`https://name@host/`). As with plain addresses, nothing is clickable while a program uses the mouse
  (hold Shift to get it back).
- A click at the left edge of a finished command block (where a failed one
  shows its red mark) selects it and opens its menu (see
  [Command blocks](#command-blocks)); the context menu inside a block has the
  same entries.
- Tabs: drag to reorder, middle click or the x button to close, mouse wheel
  over the tab bar to scroll when there are many tabs. A dot in front of each
  tab title shows its state: green for an ordinary tab, copper for a host
  group or broadcasting tab, red for a tab with live hosts (red wins). A tab
  with panes in a broadcast also shows how many of them receive, in a small
  copper chip after its title (not when pinned).
- Drag a tab to move it (Esc cancels). Double click (or Ctrl+F2) renames it;
  an empty name brings the automatic title back. Right click opens the tab menu:
  rename, colour, pin, protect, duplicate, move to a new or another
  [window](#windows), close others / to the right, close.
  Pinned tabs stay narrow at the left and only move among each other. A
  protected tab (lock icon) asks before it closes, also when its shell exits
  or the window closes. Duplicating copies the layout, directories and
  profiles; host panes start disconnected. Name, colour, pinned and protected
  are saved with the session.
- Panes can be named: context menu "Rename pane" or Ctrl+Shift+R. The name is
  shown as a small pill at the top of the pane and replaces the tab title
  that the shell would set.
- `exit` in the shell closes the pane.

## Keyboard operation

Every dialog and overlay can be used without the mouse. While one is open the
keys stay in it and never reach the shell; closing it puts the focus back on the
terminal.

- **Tab / Shift+Tab** move through all controls of the dialog (and wrap around);
  a verdigris ring shows where the focus is. It appears with the first key press
  and scales with the interface size.
- **Enter or Space** presses a button or flips a switch.
- **Arrow keys** change the choice in a segmented control or the colour scheme
  cards, step a number field (Left/Down: less, Right/Up: more; also the font
  list), move between the categories of the settings sidebar and between the
  rows of the shortcut list. Typing in a text field works as usual.
- **Esc** closes the dialog. With a text field being edited or a shortcut being
  captured, the first Esc only ends that. In the shortcut list, Enter or Space on
  a row starts capturing; while capturing, Tab and the arrow keys are captured
  as the new shortcut, Backspace or Delete removes the shortcut and Esc cancels. The host dialog is the exception: Esc
  cancels it directly.
- **Confirmations** (paste with several lines, running on live hosts): Enter
  presses the safe default (Cancel when running on live hosts, Paste for a
  paste), Tab moves to the other button, Space presses the focused one,
  Ctrl+Enter still runs a live command at once.
- **Context menu**: Up / Down / Home / End choose an entry, Enter or Space
  applies it, any other key closes the menu. It opens with a right click,
  Shift+F10 or the Menu key; every one of its actions is also in the command
  palette (Ctrl+Shift+P).
- **Notice, crash and update bars**: Ctrl+Shift+N puts the focus on their
  buttons (Tab moves, Enter or Space presses, Esc leaves).
- **Panes**: Alt+Arrows focus a neighbouring pane, Ctrl+Shift+Alt+Arrows move
  the pane (see the table above). Tabs: Ctrl+PageUp / PageDown and
  Ctrl+Shift+PageUp / PageDown; there is no Ctrl+Tab, because programs in the
  terminal need it.

Clicking into a text field does not move the focus ring; Tab continues from
where the ring was. Drop-down lists (the font, the colour scheme of a profile)
open with the mouse only; with the keyboard, Left / Right change the choice
without opening the list.

### Accessibility

Patina is built on iced 0.14, which has no accessibility tree yet. Screen
readers therefore cannot read its windows, and the icon-only buttons (tab
close, settings, search, ...) carry no spoken labels. What is there instead:
everything can be reached with the keyboard (see above), every action is in the
command palette with its full name, colours meet a contrast of at least 4.5:1
for text and 3:1 for the focus ring, and the interface scales (Settings,
Appearance). Terminal contents are not exposed to assistive technology.

## Command blocks

Every command is a block: command, output, start time, duration and exit code.
With [shell integration](#shell-integration) the shell tells Patina where each
prompt, command and output starts and ends, and how the command ended (OSC 133
`A`, `B`, `C`, `D;<exit>`). Patina then draws, quietly and only in panes that
received such marks:

- a hairline above every prompt,
- a fine red mark at the left edge of a failed command,
- the duration at the right end of the prompt line for commands that took two
  seconds or more ("3.4 s", "2 m 05 s"), in weak text and only where the line
  is empty,
- for the block under the pointer and the selected one, a small header at the
  right of its prompt row ("14:03:07 · 3.4 s · exit 1") with **Copy output**,
  **Copy command** and **More…**.

Ctrl+Shift+Up / Down jump to the previous / next prompt and select its block,
Shift+Alt+Up / Down to the previous / next failed command. Without marks, or in
a full-screen program (alternate screen), these keys go to the program as
before. A click at the left edge of a block or on its header selects it
(verdigris mark); typing clears the selection. The block menu (a click on the
left edge, **More…**, a right click inside a block, Shift+F10 on the selected
block; also "Command block: …" in the palette) offers **Copy command**, **Copy
output**, **Copy as Markdown**, **Select output**, **Save output to file**
(`<pane>-output-<date-time>.txt`, mode 600, in the recording folder) and **Run
again**, which only puts the command into the command line: Enter is yours.
The output is the plain screen text between the start of the output and the
end of the command, without trailing blanks; more than 10 MB is cut with a
note.

Without the integration (ssh sessions, other shells) blocks are estimated from
`user@host` prompts and Enter (needs [Highlight user@host in the
prompt](#userhost-in-the-prompt)): they have a lighter, dashed line, their
header says "estimated", and their exit code is unknown.

The marks are read from the byte stream and only ever *record* positions,
times and an exit status clamped to 0 to 255; text in the sequence is never
used and nothing is ever executed because of it. Everything else, split
reads, either terminator (BEL or ESC \), malformed or oversized sequences, is
ignored or tolerated, and the terminal receives exactly the bytes the program
wrote. Marks follow the text when the screen scrolls; they are dropped when
the position can no longer be determined (clear screen, `clear`, Ctrl+L,
window width change/reflow, reset, more output than the scrollback holds,
scrollback 0). Blocks grow with the scrollback and go with it, nothing is
stored in saved sessions, and no marks are made or drawn on the alternate
screen.

### Shell integration

In short: Patina sets it up by itself for local `bash`, `zsh` and `fish`; your
own dotfiles stay untouched and are loaded as before. Nothing of it reaches ssh
sessions or remote hosts: no variables, no files. To switch it off: **Settings,
Terminal, Shell, Shell integration**, or `integration = false` under `[shell]`
in `config.toml` (applies to new panes).

Setting **Terminal, Shell, Shell integration** (`[shell] integration`, on by
default). When it is on and a pane runs a plain local `bash`, `zsh` or `fish`
(decided by the file name of `$SHELL`; never `ssh`, `tsh`, host groups or other
programs), Patina starts the shell with a small generated start-up file that
first loads your own configuration and then the integration:

| Shell | How                                                                                       |
|-------|-------------------------------------------------------------------------------------------|
| bash  | `bash --rcfile <generated>`; the file sources `/etc/bash.bashrc` and `~/.bashrc` first    |
| zsh   | `ZDOTDIR=<generated dir>`; its `.zshenv` / `.zshrc` run yours, then hand `ZDOTDIR` back   |
| fish  | `fish --init-command 'source <script>'`                                                   |

Patina starts the shell as an ordinary (non-login) shell, so `--rcfile` loses
nothing: login files are not read in a terminal tab anyway. Nothing is passed
through `sh -c`, no untrusted value is put into a command line (the
generated paths must be absolute and free of quotes, `$`, backslashes,
backticks and control characters, otherwise the shell simply starts without
integration). The files come from `assets/shell-integration/` (compiled in) and are
written on demand to `$XDG_RUNTIME_DIR/patina/shell-integration/`
(else `$XDG_STATE_HOME/patina/…`, by default `~/.local/state/patina/…`) with
mode 600 in directories with mode 700; an identical file is not rewritten, so
no packaging step is needed. Every directory on the way must be yours and not
writable by others (the runtime directory must be private); otherwise the next
place is tried, and without one the shell starts without integration. The scripts keep `$?`, your `PROMPT_COMMAND` /
`PS1` / prompt functions, do nothing twice (also in nested shells) and only act
when `TERM_PROGRAM=patina` (Patina sets it, together with
`TERM_PROGRAM_VERSION`, in every pane). They do not use bash-preexec; the bash
script needs bash 4.4 or newer, and with bash 5.1 or newer its marks survive a
`source ~/.bashrc` that sets `PS1`, `PS0` and `PROMPT_COMMAND` anew. Over ssh
nothing is installed on the remote side; a remote shell that prints the same sequences is recognised as well.

### Notifications

Setting **Terminal, Notifications, Notify when long commands finish**
(`[notifications] enabled`, on by default). When a command that ran at least *N*
seconds (default 10, 1 to 3600) ends where you cannot see it (another tab or
window, another pane maximised, the hidden dropdown), the window you work in shows
a short notice at the bottom, "Command finished in web-01 (exit 0) · 42.0 s" or
"Command failed in …", for 8 seconds; a click on it (**Show pane**) brings the pane's
window forward, selects its tab and focuses the pane. Several commands that end
while the notice is shown are summed up ("3 commands finished · 1 failed"; the click
then goes to the first that failed). The pane is named by the name you gave it, the
host it was opened for, the `user@host` of its prompt or its tab's number; never by
the command or its output. A tab in the background is marked as well: a small check
in verdigris, a red warning sign after a failure, or a grey check when the exit code
is not known, in place of the close button, until you show the tab.

How the end of a command is recognised: by the shell integration (with the exit
code), or, without it (an ssh session, a shell Patina did not set up), by a prompt
with `user@host` coming back after Enter (this needs **Highlight user@host in the
prompt**; there is no exit code then). The duration is always measured by Patina.
Panes that show a remote host (opened through the host picker or a host group:
`ssh`, `tsh`) get the notice and the tab mark too, never a desktop notification: a
program on the other side can send any shell integration mark or print a prompt and
so make up a "finished command"; at worst that shows Patina's own notice.

**Also as a desktop notification** (`[notifications] desktop`, **off by default**,
shown while the notices are on): a long command of a local pane with the shell
integration then also sends a desktop notification, "Command finished" or "Command
failed (exit N)", while its pane is out of sight or the window is not focused. An
import that switches it on is marked "Check" in the import preview.

What is sent, and nothing else: the **program name** (the first word of the
command, without its path and quotes, never its arguments, and not leading `VAR=value`
assignments, which may hold secrets), the exit code, the duration and the pane
name if you gave it one. Never the output. All texts are stripped of control,
direction and markup characters and cut at 60 characters. The notification is
shown by running `notify-send` (libnotify) directly, never through a shell, with
fixed options and `--` before the texts, on its own thread and stopped after 3
seconds; if it is not installed or fails, nothing happens. At most one
notification per pane every 5 seconds and five per minute are sent.

### user@host in the prompt

Setting **Terminal, Shell, Highlight user@host in the prompt** (`[terminal]
highlight_user_host`, on by default). The `user@host` of the newest prompt
is drawn in bold colour in the terminal (no background; at least 4.5:1 on
every scheme) and is shown in the pane's header row next to its name:
verdigris, copper for root (user `root` or a `#` prompt),
red for a live host (the same `live_pattern` as the LIVE mark, matched
against the host name the prompt shows, often the short one). In a pane
opened as a live host every prompt is red. It follows `sudo -i`, `su`, `ssh`
and `exit`: the newest prompt decides.

- With shell integration the prompt's rows are known exactly, and a prompt
  without `user@host` clears the label.
- Elsewhere (ssh, tsh, root shells) only the line the cursor is on counts,
  only left of the cursor, and only if it ends there like a prompt:
  `[user@host dir]$ `, `user@host:dir$ `, `user@host dir # ` (also `%`, `>`;
  a `(venv) ` in front is fine). Text in the middle of the output never matches,
  nor does a prompt after text that output left on the row (`chris@laptop:~`
  before a bare `$ `). This is best effort: when such output and the prompt
  arrive at once (often over ssh), Patina cannot tell them apart.
- Resizing the window keeps the highlight, also for prompts of several rows
  and long typed commands.
- While a command runs, or once the prompt is not recognised, the label may be
  out of date: verdigris turns grey until the next recognised prompt (copper
  and red stay).
- A click on the label in the header row copies its host name (not the user)
  to the clipboard ("Copied: web-01"); nothing reaches the pane. The pane's
  name stays the handle for moving the pane.

Output can only colour: nothing in the terminal is clickable, nothing runs,
nothing connects.
User and host must pass the same checks as hosts Patina connects to, and are
length-limited. A program can print something that looks like a prompt, or
set a mid-grey terminal background on which the colours fade, so the label
is a hint, not a proof; the header row keeps its colours. The confirmation
before dangerous commands follows what Patina shows as live: after a typed
`ssh db-live-01` the red prompt host (or the ssh in the shell) makes the pane
ask like one opened as a live host, the same panes the input line counts as
live in red.

## Images

Programs can show pictures in a pane with the kitty graphics protocol or
Sixel, for example `chafa -f kitty photo.png`, `img2sixel photo.png`,
`timg -pk photo.png` or the previews of yazi. An image stands in the cells it
covers: it scrolls with the text, goes into the history, and disappears where
text overwrites it or the screen is cleared. Images are scaled with the font
size; a window resize can cut them.

**Settings, Terminal, Images** turns them off (`[terminal] images`). In panes
of a host and in panes running `ssh` or `tsh` in the foreground they are off
unless you turn on **Also in ssh panes** (`images_ssh`). tmux, screen, zellij,
byobu and sshpass in the foreground count as ssh too (another host may show
through them). Patina only sees the program in the foreground: a script that
runs ssh, mosh, docker or kubectl counts as local.

What is supported: kitty's direct transfer (`t=d`) of PNG, RGB and RGBA data,
also zlib-compressed and in chunks, with display (`a=T`, `a=p` with `c`/`r`
and `C=1`), query and delete. Files, temporary files and shared memory are
refused (`t=f`, `t=t`, `t=s`), so a program can never make Patina read a
file. Not supported: animation, Unicode placeholders, relative placements,
source rectangles, iTerm2 images. Sixel: colours (RGB and HLS), repeats,
raster size; unpainted pixels stay transparent, and the cursor ends up on the
image's last row at its first column.

Limits: images up to 4096 × 4096 pixels (16 MP, sides up to 10 000 px), 64 MiB
of data per transfer, 128 MiB of images per pane and 320 MiB in total (the
oldest images go first). Images are not kept in the session or in
recordings.

## Recording output

Right-click a pane and choose **Record output** (or run "Record output" from
the [command palette](#command-palette)) to write what the pane shows to a text
file. A red **REC** pill appears on the pane; click it, or choose **Stop
recording**, to end the recording. Recording is per pane, never starts by
itself, is not part of broadcast and is not restored with the session.

* The file is plain text: colours, cursor movement, window titles, links and
  other escape sequences are removed. A lone carriage return restarts the line
  (a progress bar leaves its last state), backspace deletes, tabs stay, other
  control characters and text-direction controls are dropped.
* It is a transcript of the **output**. What you type appears where the shell
  echoes it; a password typed at a prompt that does not echo is not recorded.
  The log can still contain sensitive data (typed commands, secrets shown on
  screen). Patina says so when a recording starts. Keep the files private, as
  they are by default.
* While a full-screen program (vim, htop, ...) has the screen, nothing is
  recorded; one line, `[full-screen program: output not recorded]`, marks each
  switch.
* The file starts with `# Patina output log`, the pane name or host as shown,
  the start time (local time with its offset from UTC, e.g.
  `2026-12-23T05:26:40+01:00`) and the Patina version, and ends with
  `# Recording ended <time>`. Names look like `<pane or host>-<YYYYmmdd-HHMMSS>.log`
  (UTC; the name is reduced to letters, digits, `.`, `_` and `-`). A file is
  never overwritten and a symbolic link in its place is never followed: a
  taken name gets a number.
* Folder: `$XDG_DOCUMENTS_DIR/patina-protokolle` (from the environment, else
  `user-dirs.dirs`, else `~/Documents`); change it under **Settings, Terminal,
  Recording** or with `[recording] folder = "/path"` (an absolute path or one
  starting with `~/`; a relative one is refused and the default is used). The
  folder is created with mode 700, files have mode 600. The folder must be a
  real folder of yours: a symbolic link or a folder of another user is refused;
  if other users have rights on it, Patina sets it to 700 and says so.
* The output is written by a separate thread, so a slow disk never stalls the
  terminal. Each burst of output is handed to the system at once, so little is
  lost even if Patina is killed. If the disk fills up or cannot keep up, the
  recording stops with a notice; the pane is not affected. Files are finished
  (and synced to the disk) when you stop, when the pane or tab closes, when the
  process ends and when Patina quits or is ended with SIGTERM or SIGHUP; on
  quit Patina waits up to 5 seconds for a slow disk.
* Old recordings can be deleted automatically: **Delete recordings after** (or
  `[recording] keep_days = 30`), off by default. At start and then once a day,
  files in the recording folder that were last written longer ago are deleted.
  A changed value is only used once the settings are closed and it has held
  for 30 seconds, so the values on the way (Off → 1 → 2 → … → 30 days) delete
  nothing. Only regular files with a recording's name
  (`<name>-<YYYYmmdd-HHMMSS>.log`) are touched, never links, other files or
  running recordings.
* Nothing recorded is written to `patina.log` or sent anywhere.

### Bookmarks and the scrollback

- **Ctrl+Shift+K** sets or removes a bookmark on the line where the selection
  starts (else the top visible line when scrolled back, else the cursor line;
  in the context menu: the clicked line). **Alt+PageUp / PageDown** jump between
  them, the palette lists them. A bookmark is a thin copper bar at the right
  edge and goes with its line (out of the history, `clear`, reset, reflow, a new
  session of a host pane). Main screen only; without bookmarks the keys go to
  the program.
- "Save scrollback to a file" (palette, context menu) writes the pane's
  scrollback to the recording folder as `<pane>-scrollback-<date-time>.txt`
  (mode 600). It may hold passwords or other secrets you typed or saw.
- "Open scrollback in a new pane" opens it in `$EDITOR` (or `less`), started
  directly, never through a shell. The temporary copy (mode 600, in
  `$XDG_RUNTIME_DIR/patina/scrollback`) is deleted when that pane closes, when
  Patina quits and, after a crash, at the next start.

## Profiles

A profile is a named way to start a local shell: the shell and its
arguments, the start directory, a colour scheme for the terminal text area and
a few environment variables. The built-in profile **Default** (not stored,
cannot be changed) starts your usual shell, exactly as Patina always did.

* **+** (and Ctrl+Shift+T) opens a tab with the **default profile**. The small
  arrow next to **+**, or a right click on it, opens a menu of all profiles;
  Up/Down, Home/End, Enter or Space, Esc work like in the context menu. The
  [command palette](#command-palette) has "New tab: <profile>" for each one.
* Manage them under **Settings, Profiles**: add, duplicate, delete (asks
  first), edit, and **Use for new tabs**. Changes are saved in the
  [configuration file](#configuration-file) after a short pause in typing;
  hand-edits take effect within about two seconds.
* A split pane starts with the profile of the pane it is split from, in the
  same directory. The start directory of a profile only counts for new tabs.
* Changes to a profile reach its open panes as far as they can: a new **name**
  and a new **colour scheme** apply at once (the panes follow a rename);
  shell, arguments, start directory and variables apply to panes started
  afterwards (the page says so).
* The session remembers the profile **name** per pane. A profile that no
  longer exists gives the default profile, quietly (one line in the log).
* **Colour scheme** (Global, System or any of the [colour schemes](#colour-schemes)) paints the terminal text area
  of that profile's panes (and the pane's own surface) in that scheme; the
  window, its bars and dialogs always follow the global scheme.
  "System" follows the window when it follows the system, otherwise it follows
  the desktop's scheme on its own (as "Follow system" does, see Settings).
* **Arguments** are split on white space; `'...'` keeps everything, `"..."`
  understands `\"` and `\\`, a backslash makes the next character literal.
  Nothing is expanded (no `$VAR`, `~`, globs or commands) and nothing goes
  through a shell: program, arguments, variables and directory are handed to
  the new process directly. The shell integration (command blocks) is used for
  bash, zsh and fish **without arguments**; with arguments the shell starts
  exactly as given.
* **Environment variables** are `NAME=value` (letters, digits and `_`; at
  most 32 variables, 1024 characters per value). **Do not put secrets here: they
  are stored in plain text in the config file.** Variables that would change
  how Patina starts the shell or load code into programs at start-up are refused
  (`LD_*`, `BASH_ENV`, `ENV`, `PROMPT_COMMAND`, `SHELLOPTS`, `BASHOPTS`, `PS4`,
  `BASH_FUNC_*`, `ZDOTDIR`, `TERM_PROGRAM*`, `PATINA_*`, `HOME`, `SHELL`,
  `XDG_CONFIG_HOME`, `XDG_DATA_DIRS`, `INPUTRC`, `GCONV_PATH`, `LOCPATH`, `NLSPATH`,
  `GLIBC_TUNABLES`, `PYTHONSTARTUP`, `PERL5OPT`, `NODE_OPTIONS`, `RUBYOPT`,
  `JAVA_TOOL_OPTIONS`) with a notice; `PATH` is fine. This guards against mistakes;
  the file belongs to you.
* If the shell does not exist or is not executable, or the start directory is
  not a directory, the pane starts with your usual shell or directory and a
  notice says so; a broken profile never leaves a dead pane. Only the profile's
  name and the kind of problem are logged, never a value.
* Host groups, `ssh` and `tsh` panes keep their own start; profiles are for
  local shells.

Example:

```toml
[general]
default_profile = "Work"         # unknown or empty: the built-in profile

[[profile]]
name = "Work"                    # unique, at most 40 characters
shell = "/usr/bin/zsh"           # program name or absolute path; "" = your usual shell
args = ["-l"]
cwd = "~/work"                   # absolute or ~/...; "" = the directory of the current pane
scheme = "patina-light"          # "global" (or ""), "system", or any scheme id (see Colour schemes)
env = ["EDITOR=vim", "AWS_PROFILE=staging"]   # NAME=value; no secrets, plain text!
```

A broken `[[profile]]` entry (no name, duplicate name, wrong type, bad
variable) is reported in the notice bar and costs only that entry or value.

## Snippets

A snippet is a piece of text for the shell with a name: a command you type
often. Insert one with Ctrl+Shift+S or the context menu entry "Snippets…" (the
[command palette](#command-palette) with only the snippets in it), or find it
in the normal palette by its name or description. The text goes to the focused
pane.

* **Placeholders**: `{{name}}` (a letter or `_`, then up to 30 letters, digits,
  `_`, `-` or spaces) asks for a value before the text is inserted. One small
  field for each different placeholder, in the order they appear; the same
  name twice is asked once. A live preview line shows the result (`↵` marks a
  line break). Tab moves between the fields, Enter inserts, Esc cancels. The
  values are remembered for the next use while Patina runs (never saved).
  `{{` that does not form a placeholder stays as it is.
* **Values are inserted as typed**, no quoting for the shell is added. But a
  value can never carry a line break or another control character (they are
  removed as you type, with a hint), so a value cannot add a second command.
  The line breaks you wrote into the snippet itself are kept.
* **Send Enter** presses Enter after the text. Without it the text is only
  inserted, and you press Enter yourself.
* **It goes the way pasted text goes**, nothing shorter: with broadcast on it
  reaches every participating pane; a text with a line break (or with Enter) into
  several panes asks first, like a multi-line paste; in a live pane a dangerous
  command asks as it does when typed or pasted (the question shows the text
  including the Enter). The text uses bracketed paste if the program asked for
  it, Enter follows outside of it.
* Manage them under **Settings, Snippets**: add, duplicate, move up or down,
  delete (asks first), name, optional description, text (several lines),
  "Send Enter". The page lists the placeholders it found. A name must be
  unique, a text must not be empty (at most 8 KB, at most 12 different
  placeholders, 200 snippets); what cannot be applied is explained below the
  field and not applied. **Do not put secrets into snippets: they are stored
  in plain text.**
* They live in `$XDG_CONFIG_HOME/patina/snippets.toml` (mode 600, written
  atomically), separate from `config.toml`. Hand-edits are picked up within
  about two seconds. Entries that cannot be used (no or too long name, empty or
  too long text, control characters, duplicate names, too many placeholders)
  are left out with one notice (counts only; nothing of a snippet is ever
  logged). Before Patina rewrites a file that had such entries it keeps a copy
  as `snippets.toml.bak`.
* **Where a snippet is offered**: optionally limit it to host name patterns
  (`web-*`, `db?.example.com`), host lists or groups, profiles, or local panes
  (any of them fits; nothing set = everywhere). The host of the focused pane
  counts: the host Patina connected it to, an ssh/tsh running in it, or the
  host its prompt shows. With broadcast on, a snippet is offered only if it
  fits every participating pane. The palette row "Show hidden snippets" lists
  the others dimmed, with what they are for; inserting one of them asks first.
  The snippets page shows whether the snippet fits the current pane. This is a
  convenience, not a safety check: the live host guard still applies. Older
  versions of Patina ignore these settings (with a notice).
* Snippets are not part of the session and need no network.

Example (`\n` is a line break; write the text on one line, in quotes):

```toml
[[snippet]]
name = "Disk usage"
description = "Largest folders here"       # optional
text = "du -h --max-depth=1 | sort -h | tail"
enter = true                               # press Enter after the text (default false)

[[snippet]]
name = "Copy to host"
text = "scp {{file}} {{user}}@{{host}}:~/"

[[snippet]]
name = "Two steps"
text = "cd {{folder}}\nls -la\n"

[[snippet]]
name = "Restart nginx"
text = "sudo systemctl restart nginx"
hosts = ["web-*"]                          # host name patterns (* and ?)
host_lists = ["Production"]                # members of a host list, tabs of a group
profiles = ["Work"]                        # shell panes of a profile
local = true                               # panes without a remote host
```

## Windows

* Ctrl+Shift+M or "New window" in the command palette opens another window
  (at most 16) with a fresh tab in the directory of the focused pane.
* To move a tab to another window, use the tab menu ("Move to new window",
  "Move to window 2", …) or drag the tab out of the tab bar: dropped on another
  Patina window it joins the tabs there, dropped anywhere else it opens in a new
  window. A moved tab leaves its host group, and its panes leave their
  broadcast. On Wayland the compositor decides whether Patina sees where a tab
  was dropped; if not, the tab opens in a new window.
* A broadcast can span windows: choose its panes with "Choose panes…" or click
  mode (see [Choosing panes for a broadcast](#choosing-panes-for-a-broadcast)).
  Every tab with panes in a broadcast shows a copper count of the panes that
  receive; the menu names the window of each pane ("Window 2 · web"). The
  live confirmation, the paste question and the input line count and check
  the panes of every window; the input line shows in red how many of its
  targets are live ("2 live"), also in tabs and windows you do not see.
* The close button of a window closes it with its tabs (protected tabs ask
  first). Patina ends with its last window.
* The settings open in the window they were called from and apply to all
  windows.
* The [session](#session) keeps every window with its tabs and size.

### One Patina, dropdown window

* Starting `patina` while Patina runs opens a new window in the running
  Patina (in the folder it was started in) instead of a second program.
  `patina --new-instance` starts a separate Patina; **Settings, General, One
  Patina for all windows** (`general.single_instance`) turns this off.
  `patina --toggle` reaches the running Patina either way (only that one has
  the dropdown window).
* `patina --toggle` shows and hides the **dropdown window**: a Patina window
  at the top of the screen with tabs of its own. It starts Patina if it is not
  running. Its close button and minimise button hide it, its tabs keep
  running; closing its last tab ends it. Patina keeps running while only the
  hidden dropdown window is left; `patina` opens a normal window again. A
  Patina that later starts cannot reach (`--new-instance`, or no
  `$XDG_RUNTIME_DIR`) never hides its dropdown window: it closes and
  minimises like a normal window, and a saved one opens as a normal window.
* **Settings, General, Dropdown window**: height and width (percent of the
  screen), the screen, always on top, hide when another app gets the focus
  (`[dropdown]` in `config.toml`). Changes apply the next time it shows.
* A desktop shortcut for it, in GNOME: **Settings, Keyboard, View and
  Customise Shortcuts, Custom Shortcuts, +**: name `Patina dropdown`, command
  `patina --toggle` (for the AppImage its full path), shortcut e.g. F12.
  Or in a terminal (the third command *replaces* the list of custom shortcuts:
  add the entries the first command shows, if there are any):

  ```sh
  gsettings get org.gnome.settings-daemon.plugins.media-keys custom-keybindings
  P=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/patina-toggle/
  gsettings set org.gnome.settings-daemon.plugins.media-keys custom-keybindings "['$P']"
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P name 'Patina dropdown'
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P command 'patina --toggle'
  gsettings set org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:$P binding 'F12'
  ```

* Limits under Wayland (GNOME): an app cannot have a global shortcut of its
  own (hence the desktop shortcut), cannot place its window, keep it on top or
  hide it. So the dropdown window opens as a normal window of the chosen size
  where the desktop puts it (usually on the screen with the pointer), and
  hiding closes it on the screen while its tabs stay. **Super+Up** maximises
  it, **Alt+Space** opens the window menu with "Always on Top". Without an
  activation token from the launcher GNOME may show "Patina is ready" instead
  of focusing the window. Top placement, the screen choice and always on top
  work on X11.
* The running Patina listens on a socket in `$XDG_RUNTIME_DIR/patina/`
  (folder mode 700, socket mode 600, only your own user is accepted). A start
  can only ask for a new window or the dropdown window; without
  `$XDG_RUNTIME_DIR` every start is a separate Patina.

## Saved layouts

A layout is a tab, a whole window or all windows kept under a name: its tabs, splits with
their ratios, and per pane the working directory, name and profile, plus the
tab names and tab options. Host panes keep only host, user and ssh or tsh.

* Save one from the [command palette](#command-palette): "Save tab as
  layout…", "Save window as layout…" or, with several windows, "Save all
  windows as layout…". The settings then show it under
  **Settings, Layouts**, with the cursor in its name.
* Open one from the palette ("Open layout: …") or the menu at "+". Its tabs
  are added after the ones there are; the tabs of its other windows open in
  new windows. Host panes open disconnected and show
  "Connect"; nothing connects by itself.
* **Settings, Layouts**: rename, delete (asks first), and choose what
  Patina opens **on start**: the last session (default), a start layout,
  or both (the start layout, then the other tabs of the last session). With
  both, the start layout's tabs open as saved at every start: changes in them
  are kept only by saving the layout again. Starting Patina again while it
  runs opens one new window with a fresh tab in the running Patina (a
  separate `patina --new-instance` starts with one fresh tab).
* They live in `$XDG_CONFIG_HOME/patina/layouts.toml` (mode 600, written
  atomically; at most 100 layouts, 64 tabs and 256 panes each); the start
  layout is `general.on_start` and `general.start_layout` in `config.toml`.
  A layout with anything doubtful in it is left out with one notice, and the
  file is kept as `layouts.toml.bak` before Patina rewrites it.
* A pane with a profile starts that profile's program when the layout opens,
  so only use a `layouts.toml` from someone else after reading it.

```toml
[[layout]]
name = "Ops"
active = 0                    # the tab shown after opening

[[layout.tab]]
name = "api"                  # optional
color = "copper"              # optional: verdigris, copper, blue, red
pinned = true                 # optional; protected = true asks before closing
split = "beside 0.5 pane below 0.3 pane pane"

[[layout.tab.pane]]           # one per "pane", in order
cwd = "/srv/api"

[[layout.tab.pane]]
host = "web01"
user = "admin"
connect = "ssh"               # or "tsh"

[[layout.tab.pane]]
profile = "Work"

[[layout.tab]]
window = 2                    # only in layouts of several windows: 1, 2, … in order
shown = true                  # optional: the tab this window shows (else its first)
```

## Groups and broadcast

A host group opens one pane per host, each running its own program (such as
`ssh`) directly, without a shell. The panes form an even grid; larger groups
are spread over several tabs (12 panes per tab by default), titled like
"DNS live (1/2)". Each pane is named after its host.

Broadcast sends what you type in one pane to several panes at once.
Ctrl+Shift+B or the broadcast button in the title bar (while on, it shows how
many panes receive your input) opens the broadcast menu; Up / Down move,
Enter chooses, Esc closes it:

- Without a broadcast it offers "To all panes in this tab" and, in a group
  tab, "To all panes of the group" (every pane of all its tabs), "Choose
  panes…" and "Click panes in the window…" (see
  [Choosing panes for a broadcast](#choosing-panes-for-a-broadcast)).
  Enter right away starts the group's broadcast in a group tab and the tab's
  otherwise. Below come your saved selections and the recent commands of the
  input line (see
  [Saved selections and the broadcast history](#saved-selections-and-the-broadcast-history)).
- While a broadcast is on, it shows "Broadcast to 3 of 4 panes", one check
  box per pane (Space or Enter leaves a pane out or takes it back in; the menu
  stays open), "Add more panes…", "Click panes…", "Save selection…", "Copy
  host names" (see [Copy host names](#copy-host-names)), "Show last result"
  (see [Comparing the outputs](#comparing-the-outputs)), the recent commands
  and "Stop broadcast", where Enter lands.
- Several broadcasts can run side by side, for example one per tab; a pane
  takes part in one at most. A pane split off a participating pane joins its
  broadcast.

- Participating panes have a copper border with a soft glow and a "Broadcast"
  pill. Click the pill (or use the context menu) to exclude a pane; it then
  shows "Broadcast off", is dimmed and only gets what you type into it directly.
- Keys are encoded for the pane you type in and sent unchanged to the others.
- A paste goes to all participating panes. If it contains a line break, Patina
  asks first ("Paste 3 lines into 4 panes?"; Enter pastes, Esc cancels).
- The input line (Ctrl+Shift+I) at the bottom of the tab sends its text plus
  Enter to all participating panes, also those in other tabs and windows; in
  red it shows how many of them are live. Opening it starts a broadcast if the
  tab has none (as Enter in the menu would); stopping the broadcast closes it.
- Hosts whose names match the live pattern are marked, and dangerous commands
  ask before they reach them, see [Live hosts](#live-hosts).
- When ssh/tsh ends in a pane opened for a host, the pane stays open with its
  output and a bar "Connection ended (exit code N)". R (or "Reconnect")
  starts the connection again in the same pane, Enter or Esc (or "Close")
  closes it; other keys do nothing. R reconnects only the pane you press it
  in, also while broadcast is on, and ended panes get no broadcast input. A
  pane waiting to be connected shows "Disconnected – host": Enter (or
  "Connect") connects it, Esc does nothing, "Connect all" connects every such
  pane of its group. Shell panes still close on `exit`; to close host panes
  the same way, switch off "Keep panes open when a connection ends".

When a session is restored, group tabs keep their title, layout and group,
and every host pane keeps its name and broadcast exclusion. The panes come
back disconnected ("Disconnected – host"): nothing connects by itself.
"Connect" (Enter) connects one pane, "Connect all" every pane of the group
across all its tabs. Broadcast starts off.

### Choosing panes for a broadcast

"Choose panes…" in the broadcast menu (or "Broadcast: choose panes…" in the
command palette) opens a card with every pane of every window: a check box,
its tab (with "Window 2 · …" while several windows are open), its name, the
`user@host` its prompt shows and a LIVE mark. "Start broadcast" makes the
checked panes one broadcast; with a broadcast on, "Add more panes…" opens the
card with its members checked, and "Apply" makes the broadcast exactly the
checked panes. A broadcast chosen this way stays as it is: a pane split off
one of its panes does not join it.

- The filter field takes patterns separated by commas or spaces, such as
  `*-live-*, dns-*`. A pattern with `*` or `?` must match a whole host name or
  the whole pane name; one without them matches anywhere in either, as for
  the [live pattern](#live-hosts). Case does not matter.
- "All panes", "Only live" and "Without live" narrow the list further; "All",
  "None" and "Invert" change only the panes the filters show.
- Up / Down move, Tab checks or unchecks a pane and moves on, Enter applies,
  Esc cancels. What you type goes to the filter, never to a pane.

Click mode ("Click panes in the window…" / "Click panes…" in the menu,
"Broadcast: click panes…" in the palette, or "Click in window" in the card)
chooses panes right where they are, in every window: a click on a pane
chooses it (copper frame, "Selected") or leaves it out again; the other panes
are veiled. A bar at the bottom of each window counts the chosen panes.
Enter (or "Apply") makes them the broadcast, Esc (or "Cancel") leaves
everything as it was. Meanwhile no key, paste or click reaches a pane; the
tabs can still be switched (also with Ctrl+PageUp / Ctrl+PageDown) to choose
panes in other tabs.

### Saved selections and the broadcast history

"Save selection…" in the broadcast menu saves the running broadcast under a
name, as host names and patterns (never as panes): the hosts of the panes
that receive input, and the patterns typed in "Choose panes…". Without a
broadcast the menu lists the saved selections (up to eight; the palette has
them all as "Broadcast selection: name") with the number of open panes each
takes in and a LIVE mark. Choosing one starts a broadcast over the panes open
right now whose host is in it or whose host or pane name matches one of its
patterns. Nothing is connected: hosts without an open pane are only counted
("2 hosts of “DNS live” are not open."). Settings → Hosts & Broadcast →
"Saved broadcast selections" adds, edits and deletes them. They live in
`~/.config/patina/broadcast-selections.json` (readable only by you, at most
1 MiB: a change that would make it larger is refused); a file Patina cannot
read is never overwritten. A file with entries Patina had to leave out is
copied to `broadcast-selections.json.bak` before the next save rewrites it,
and a hand edit Patina has not read yet is read instead of overwritten
(repeat your change then).

The broadcast history keeps the commands you send with the input line, with
their time and the hosts they went to, never their output. Keystrokes typed
into panes, pastes and snippets are not kept, and neither is a command that
starts with a space (as with bash's `ignorespace`) or one that the live host
question cancelled. A line sent while one of its panes waits for a password
is the password: it is never kept and its outputs are not compared. Patina
sees that when the pane's program reads without echo (a local `sudo`, `su`,
ssh's own prompt) or when the line the cursor stands on asks for one
(`[sudo] password for chris:`, `web01's password:`, `Enter passphrase…:`,
also on the far side of ssh, where only that text tells). "Recent commands" in the broadcast menu shows the five
newest ("uptime · 19:49 · 6 hosts"), the palette all of them ("Broadcast
history: uptime"). Choosing one puts it into the input line of the tab
(opening it, and with it a broadcast over the tab, if needed); it is never
sent until you press Enter there. The history stays in memory (the 100
newest) unless "Keep the broadcast history after a restart" (Settings →
Hosts & Broadcast → "Broadcast input line") is on: then the newest (up to 200,
as many as fit into 1 MiB) are also kept in
`~/.local/state/patina/broadcast-history.json`, readable only by you.
Switching the setting off deletes that file; "Clear broadcast history"
forgets everything.

### Comparing the outputs

After a command of the input line that goes to two panes or more, Patina
collects what each pane prints, only in memory, until the pane has been quiet
for 1.5 seconds after a new prompt (at most 30 seconds, or until the pane
ends), and groups equal outputs. The input bar counts the panes meanwhile
("Comparing… 4/6") and then shows "Same output" (only when every pane
answered alike; panes without a proper answer count as groups of their own)
or "3 groups"; the largest
group is the reference, and every pane whose output differs gets a pill
"Differs · B" beside its "Broadcast" pill ("No answer", "Still running" or
"Full-screen" for panes that ended, timed out or ran a full-screen program).
Nothing opens by itself: the button in the bar, a pill, "Show last result"
in the broadcast menu or "Broadcast: show last result" in the palette open
the result card.

- What naturally differs between hosts does not count: each pane's own host
  names and addresses, dates, times and process ids. The same output always
  stays in one group, also when it names some of the hosts (a shared
  `/etc/hosts`). "Ignore numbers" and "Ignore IP addresses" in the card group
  again without numbers or any addresses.
- The output is what came after the echo of the command and before the next
  prompt; with Patina's shell integration the shell marks it exactly.
- The card lists each group with its panes and the first lines of its output
  ("B · 1 pane · differs from line 3 on"). A pane's chip shows that pane, in
  whatever window and tab it is; the card never types anything. "Stop and
  compare" stops waiting for slow panes (a pane whose prompt is back counts
  as answered, the others as "Still running"), "Clear marks" removes the
  pills. A pane's output ends when the pane is done: what it prints later is
  not compared.
- "Copy as text" and "Copy as Markdown" in the card put the result on the
  clipboard as a short report for a ticket or a chat: the command, the time
  (UTC), the counts, and per group its hosts and the first lines of its
  output ("… 8 more lines" when there are more). "Host names only" leaves
  the outputs out. The headings follow the interface language.
- "Select only outliers (2)" in the card opens "Choose panes" with exactly
  the panes outside the reference group checked: the other groups and the
  panes still running or showing a full-screen program (not the ones that
  ended or were closed). Nothing changes and nothing is sent until you press
  "Apply" there; then those panes are the broadcast and the next command of
  the input line goes only to them.
- The output is kept for one command at a time, at most 64 KiB per pane (less
  with more than 200 panes), and is dropped with the next command of the
  input line (also one that is not compared) or when the broadcast ends; it
  is never written anywhere (only a report you copy reaches the clipboard).
  At most 2000 lines of 4096 characters are compared; a longer output is
  marked "Output cut: only its start is compared", and cut outputs are
  compared on the lines all of them have.
  Settings → Hosts & Broadcast → "Compare outputs after input line commands"
  switches it off.

### Copy host names

"Copy host names" puts host names into the clipboard, one per line, each once
(case does not count), without a line break after the last one, so a paste
into a shell runs nothing by itself:

- in the tab menu (and "Copy host names" in the palette): the hosts of every
  pane of the tab, or of all tabs of its group in every window, also of ended
  panes and those left out of the broadcast;
- in the broadcast menu (and "Broadcast: copy host names" in the palette):
  the hosts of the panes that receive the broadcast, in every window.

A pane's host is the one Patina opened it for, else the ssh/tsh running in
it, else the remote host its prompt shows. Only valid host names are copied;
local shells are skipped. Pasted into "Open hosts", the list opens the hosts
again.

### Group actions and failed connections

The tab menu of a tab with host panes (and the command palette) has:

- **Reconnect all**: every host pane of the tab, or of all tabs of its group
  in every window, connects again; running connections end first.
- **Reconnect ended connections**: only the ended and disconnected ones
  connect again; running ones are left alone.
- **Disconnect all**: every running connection ends. The panes stay where they
  are, with their names and live marks, and show "Disconnected – host" with
  "Connect".

Before a running connection ends, Patina asks ("Disconnect 4 running
connections?", naming live hosts among them); Cancel is the default, Enter and
Esc keep everything. Reconnecting builds and checks the ssh/tsh command again,
as when the host was opened.

**Failed connections…** (tab menu, or "Failed connections" in the palette)
lists the connections that ended with an exit code other than 0, by a signal,
or could not start: host, how it ended, the time, the group and the last lines
the pane showed. From a group's tab it shows that group ("Show all groups"
lifts the filter). "Go to pane" shows the pane in its tab and window,
"Reconnect" connects an ended one again, "Reconnect all ended" all listed ones,
"Clear the list" forgets them. The list is kept in memory only (at most 50
entries) and never saved; a normal logout (exit code 0) and "Disconnect all"
are not failures.

### Host quick picker

Ctrl+Shift+H opens a search over all hosts Patina knows: `~/.ssh/config`,
your host lists, the history and Teleport (each can be switched off in the
settings). Type to filter (fuzzy); each row shows its source.

- Up / Down move, Tab (Shift+Tab) selects a row and moves on, a click
  selects too. Enter opens the selection, or the highlighted host without one.
  A double click opens that host alone. Esc closes.
- One host opens in a new pane, several as a group (named after their host
  list if they all come from one).
- User: empty leaves it to the host's own user or ssh; a name here applies to
  all hosts.
- A host name no source knows (also `user@host`) is offered as "Connect to
  ...", so any host can be reached.
- ssh/tsh start directly, without a shell; names are checked strictly first.
- History: hosts opened this way, and hosts reached with `ssh` or `tsh ssh`
  in a pane (Patina checks the pane's foreground process every 3 seconds).

### Command palette

Ctrl+Shift+P opens one search over everything Patina can do: all actions
(with their current shortcuts, also rebound ones), the settings pages, your
open tabs, your saved host lists, your [snippets](#snippets) and the profiles. Type to filter: a fuzzy match on the
title in English and German alike, matched letters are highlighted. Without a
query the entries you ran last come first.

- Up / Down (wrapping), PageUp / PageDown, Home / End move, Enter or a click
  runs the entry, Esc closes. The palette closes first, then the entry runs.
- Actions that cannot do anything right now are not listed (prompt jumps
  without command marks, Copy without a selection, tab and pane moves with only
  one tab or pane). The word editing keys are not listed: they are key presses
  for the shell, not commands.
- A host list opens the "Open hosts" dialog filled with that list; nothing
  connects until you press "Open" (see below).
- "What's new" shows the release notes (see Updates).

### Open a host list

Ctrl+Shift+L (or "Open host list…" in the context menu) opens a dialog for
any list of host names: paste it from a spreadsheet, a ticket or a file.

- Host names may be separated by line breaks, spaces, tabs, commas or
  semicolons; `#` starts a comment. Duplicates are removed (the count then
  reads "22 of 24 unique"; case and the brackets of an IPv6 address do not
  matter), entries that are no valid host name are listed in red and skipped.
- User: "No user" (ssh decides), "Own user" (your login name on the computer
  the list is opened on) or "Other user" (the name in the field). It applies to
  the hosts without their own user; an entry's own `user@host` always wins.
- Find and replace changes the host names in the list: plain text, case is
  ignored, users are left alone. "Only at the end" replaces only a matching
  end; with an empty search it appends the replacement to every host (short
  names to full names). The right column shows each host before and after;
  "Replace" stays off while a result would be no valid host name. Replace
  rewrites the list one entry per line (comments are dropped); "Undo" brings
  it back.
- "Save as host list" stores the hosts under a name (an existing list with
  that name is replaced), with the user choice and each host's own user.
- Ctrl+Enter or "Open" opens one host in a new pane, several as a group (see
  above). Esc cancels.

### Host notes

Settings → Hosts & Broadcast → "Host notes" keeps a short note per host, one
per line: the host name, then the note (`web01 Primary web server`). A note is
one plain line of at most 120 characters (line breaks, control and invisible
characters are removed); a line without a valid host name (also `user@host`),
without a note, or for a host that already has one is named in red, and
"Save notes" waits until every line is a note. Host names are matched without
regard to case.

A note shows in the header row of the host's panes (cut to 40 characters; the
whole note is its tooltip) and in the host's row of the quick picker. It is
only shown, never searched or sent anywhere. Saved notes show at once; a note
edited by hand in `hosts.toml` shows when the quick picker opens next.

A host list can be marked "Only on this device" in its editor (the list shows
"This device"): an export of the settings leaves such lists out. Saving a list
from the "Open hosts" dialog keeps that mark.

Notes and the mark live in `hosts.toml` (`[[note]]` tables with `host` and
`text`, `device_only = true` in a `[[list]]`), as do a list's user (`user =
"root"`, or `own_user = true` for "Own user") and hosts with their own user
(`hosts = ["web01", "admin@web02"]`). An older Patina still reads the lists
of such a file (it skips `user@host` entries and treats an "Own user" list as
one without a user) and backs it up to `hosts.toml.bak` before it rewrites it.

## Colour schemes

Besides **Patina Dark** and **Patina Light** (and "Follow system", which always
picks one of these two) there are five more built-in schemes, each with all 16
ANSI colours, the terminal colours and every colour of the interface:

| Scheme          | Kind  | Id              | Notes                                                       |
|-----------------|-------|-----------------|-------------------------------------------------------------|
| Blue White      | light | `blue-white`    | white and blue-grey surfaces, blue accent                   |
| Deep Blue       | dark  | `deep-blue`     | dark navy surfaces, blue accent                             |
| Graphite        | dark  | `graphite`      | neutral grey without a colour cast, cyan accent             |
| Paper           | light | `paper`         | neutral off-white (not the warm Patina Light), violet accent |
| High Contrast   | dark  | `high-contrast` | pure black, white text, yellow accent, strong borders; main text pairs at 7:1 or more |

Only the Patina schemes use the verdigris brand accent. Every text pair of the
new schemes reaches a contrast of at least 4.5:1 (WCAG); the ANSI colour that
stands for the background (black on dark, white on light schemes) needs 3:1.
Patina Dark and Light keep exactly the colours of the original designs.

Choose a scheme under **Settings, Appearance** (cards with a preview; the arrow
keys move through them), in the **command palette** ("Color scheme: ...") or in
the config file (`scheme = "graphite"`). A profile can use any scheme for its
terminal area (see [Profiles](#profiles)).

### Your own schemes

Put a TOML file into `$XDG_CONFIG_HOME/patina/themes/` (by default
`~/.config/patina/themes/`; Patina never creates the folder or any file in it).
The file name without `.toml` (letters, digits, `-`, `_`) becomes the id
`custom:<name>` in lower case, e.g. `plum.toml` is `custom:plum`; use it as
`scheme = "custom:plum"` in the config file or pick it in the settings, where
it appears after the built-in schemes. New, changed and removed files are
picked up within about two seconds, no restart needed. If the scheme in use is
removed, Patina Dark is used (a profile falls back to the global scheme) and a
notice says so.

Only `name` is required. Everything you do not set comes from the scheme you
`extends` (a built-in id) or, without `extends`, from Patina Dark (or Patina
Light when `light = true`). Setting `accent` also derives the translucent
accent colours (soft fill, border, glow) unless you set them too. Colours are
`"#RRGGBB"`; in `[colors]` also `"#RRGGBBAA"` (alpha) is allowed.

```toml
name = "Plum"               # required, at most 40 characters
light = false               # light schemes get dark-on-light treatment; default: like `extends`, else false
extends = "deep-blue"       # optional: patina-dark, patina-light, blue-white, deep-blue, graphite, paper, high-contrast

[colors]                    # the interface; all keys are optional
window = "#0a101e"          # behind the panes and the title bar
pane = "#0e1628"            # pane background (also the terminal background)
pane_excluded = "#0c1322"   # a pane that is left out of a broadcast
card = "#17223a"            # menus, dialogs, cards
scrim = "#04070f99"         # dimming behind dialogs
banner = "#13253f"          # update banner
line_subtle = "#dbe6ff12"   # pane border
line = "#dbe6ff1a"          # card border
line_divider = "#dbe6ff14"
line_strong = "#dbe6ff29"
fill_subtle = "#dbe6ff0f"   # hover fills and neutral buttons
fill_faint = "#dbe6ff12"
fill_button = "#dbe6ff14"
fill_button_hover = "#dbe6ff21"
inset = "#0000002e"         # dark area inside a card
text = "#e8eefa"
text_secondary = "#bfcbe0"
text_tertiary = "#9aa8c2"
text_weak = "#8493b0"
text_icon = "#cdd7ea"
link = "#8fb4ff"
link_hover = "#b8d0ff"
accent = "#c06ad8"          # fill of the accent (selection, switches, primary buttons)
accent_hover = "#d58be8"
accent_text = "#e0a6f0"     # accent as text or icon
accent_soft = "#c06ad829"
accent_soft_strong = "#c06ad82e"
accent_border = "#c06ad899"
accent_border_soft = "#c06ad880"
accent_glow = "#c06ad81f"
on_accent = "#0a101e"       # text on an accent fill
focus_ring = "#e0a6f0"
copper = "#b87333"          # broadcast
copper_hover = "#c98a4b"
copper_text = "#c98a4b"
copper_text_strong = "#e3b07a"
copper_soft = "#c98a4b2e"
copper_border = "#c98a4bb3"
copper_border_soft = "#c98a4b80"
copper_glow = "#c98a4b1f"
on_copper = "#0a101e"
danger = "#ff9a8f"          # warning and live text
danger_soft = "#ff7b6e29"
danger_soft_strong = "#ff7b6e3d"
info = "#7fd0e8"
info_soft = "#5fb8d624"
shadow = "#0000008c"

[terminal]                  # the terminal area; "#RRGGBB" only
foreground = "#e3eaf8"      # default: `text` when set, else from the base
background = "#0e1628"      # default: `pane`
cursor = "#b87333"          # default: `copper` when set, else from the base
selection = "#1f3358"
search_match = "#5a4a24"
search_match_active = "#b87333"
# the 16 ANSI colours, either as a list (in order black, red, green, yellow,
# blue, magenta, cyan, white, then the bright ones) ...
ansi = ["#5a6a90", "#ff7b72", "#7ee08f", "#f0c674", "#7aa7ff", "#d49bf0", "#6fd6e6", "#cfd8ea",
        "#6b7aa0", "#ff9a92", "#a0f0ac", "#ffd98f", "#9cc0ff", "#e2b4ff", "#9aebf5", "#ffffff"]
# ... or single colours by name (they win over the list):
# red = "#ff6060"            # black red green yellow blue magenta cyan white and bright_<name>
```

Problems never stop Patina. A value that is not usable (bad hex, wrong type,
unknown key) is skipped and the base value stays; a file without a usable name,
a name that another scheme already has, a file over 32 KB, a link or other
non-regular file, or a file name with other characters is skipped as a whole.
Each file with problems gives one notice with its name and the reasons (never
the values), and the log gets the file name and the kind of problem only. At
most 32 files are used; files that do not end in `.toml` and folders are
ignored. A scheme whose text, accent text, warning text or terminal colours fall
below 4.5:1 is still used, with a warning in the notice. Symbolic links are not
followed (a link is reported).

### Transparency

**Settings, Appearance, Background opacity** makes the terminal area
see-through (30 to 100 %, `background_opacity`). Tabs, bars, menus and the gaps
between panes stay opaque; text and coloured cell backgrounds (htop, mc) are
drawn as usual. Light schemes stay more readable with a higher opacity.

A window can only be see-through if it was created that way, so switching from
opaque to see-through (and blur) takes effect after a restart of Patina; other
values and going back to opaque apply at once. It needs a compositing desktop
and the GPU renderer; the software renderer stays opaque.

**Blur** behind the terminal (`blur`) is only offered by KDE Plasma on Wayland.
GNOME (and X11 in general) does not offer it to applications, so the setting
has no effect there.

## Performance meter

A small meter in the title bar, between search and broadcast, shows how your
own computer is doing. It is off by default: turn it on in **Settings,
Performance meter** (`[meter] enabled`). Switched on, it shows CPU, load
(1 minute), memory, network down/up, VPN and a UTC clock. Each value has an
icon and turns from green to copper to red at thresholds you can change
(load counts per CPU core, the battery warns when low).

More values can be switched on and ordered there: CPU per core and frequency,
load 5/15, swap, pressure (PSI cpu/memory/io), network per interface, disk
rate and fill of a mount, temperature, fans, GPU load and temperature (AMD and
Intel from `/sys`, NVIDIA through the driver's `libnvidia-ml.so.1`, loaded
only when a GPU value is on), battery, uptime, a second clock, Patina's own
CPU and memory, and the number of open `ssh`/`tsh` connections started in
Patina. VPN is "on" when an interface matching `cscotun*`, `tun*`, `vpn*`
(NetworkManager VPNs such as openconnect/AnyConnect) or `wg*` (or your own
patterns) is up, or, with "Detect tunnels by type" (on by default), any
WireGuard, tun or tap interface whatever its name (tap devices on a bridge,
the ports of virtual machines, are left out). The meter shows the tunnel's
name, the tooltip and the card list the tunnel interfaces. Under "VPN names"
you can give the tunnels found on this computer a display name ("Firma",
"Privat"): the meter shows it instead of the interface, the tooltip both
(`Firma (wg0) ✓`). The names belong to this computer and are never exported.
When the window is narrow, values are left out from
the end; the tab strip always ends left of the meter and scrolls (mouse wheel)
with faded edges.

Click the meter for a card with the last 5 minutes of each value and the top 5
processes by CPU and memory (process names as `ps` shows them, also those of
other users).

How it measures: one background thread reads `/proc` and `/sys` of this
computer, nothing else (no programs, no network, never a remote host), and only
the values that are shown. It samples every 2 s (0.5 s to 60 s), every 5 s
while no Patina window has the focus, and not at all while all windows are
minimised. On Wayland Patina only learns of minimising through its own
minimise button; minimised by the desktop it keeps the 5 s pace. A source that
answers slowly twice (for example the fill of a mount on a hanging network file
system, which is given up after 1 s) is left out until the meter is switched off
and on again.

## Extras

Small conveniences in **Settings, Extras** (`[extras]`), each with its own
switch and all off by default.

Copy and paste:

- **Copy as Markdown** adds "Copy as Markdown" for the selection to the pane
  menu and the palette: the selection in a fenced code block. A command block
  always offers it, as a `console` block (`$ command`, then its output).
- **Copy without prompts**: copying a selection leaves out the prompts of
  command blocks and the spaces at line ends; the block menu gets "Copy command
  and output". Needs the shell integration; a zsh right prompt stays.
- **Clean up pasted text**: typographic quotes (`“ ” ‘ ’`), dashes (`—` becomes
  `--`, `–` becomes `--` before a long option and `-` elsewhere), the ellipsis,
  no-break and thin spaces become plain characters, and invisible characters
  (zero-width spaces, soft hyphens, direction marks) are removed, before the
  live-host check and the paste confirmation see the text. A short hint says
  how many characters were replaced. Snippets and the broadcast input line are
  not changed; emoji built with zero-width joiners fall apart.
- **PuTTY mode**: selecting copies to the clipboard at once, a right click
  pastes the clipboard, Shift+right click opens the menu (the Menu key and
  Shift+F10 too). Programs that use the mouse (mc, htop, vim with `mouse=a`)
  still get the right click.

Hosts and groups:

- **Ctrl+click on host names**: host names (`web-01.example.com`), IPv4 and
  IPv6 addresses and `user@host` in the output are underlined under Ctrl; a
  click opens the quick connect with the host typed in. Nothing connects until
  you press Enter there. URLs win over host names inside them; file names
  (`main.rs`, `nginx.conf`), versions and times are left alone.
- **Word boundaries for double click**: "Standard" (as before), "Hosts" (`@`,
  `/`, `=` and similar also end a word, so a double click on
  `root@web-01.example.com:/var` selects the host name) or your own characters.
- **Name tabs after the ssh host**: a tab without a name of its own shows the
  host its active pane is connected to (opened as a host, or `ssh` typed in the
  shell), and the shell's title again when the connection ends.

Display and control:

- **Dim inactive panes**: in a tab with several panes, the text of the panes
  without the focus fades toward the background (strength 10 to 70 %).
- **Start time at command blocks**: the time each command started, at the right
  end of its prompt line (with its duration when it ran long), in the zone of
  the meter's clock (`[meter] clock`, UTC or local). Needs the shell integration.
- **Progress in the tab**: programs that report progress with `OSC 9;4` (as
  for Windows Terminal and ConEmu) show a thin bar at the top of their tab:
  green with the share done, red after an error, copper while paused, faint
  across the tab without a percentage. It goes when the program clears it, the
  command finishes or nothing came for 15 minutes.
- **Visual bell**: the bell lights the pane up briefly (at most once a second)
  and puts a bell on its tab while the tab is in the background. Never a sound.
- **Focus follows the mouse**: the pane under the pointer gets the keyboard
  focus after 150 ms, not while you drag, a menu or dialog is open or you type
  in a search bar or name field. It never switches tabs or windows.
- **Zoom panes with Ctrl+mouse wheel**: only the pane under the pointer changes
  its text size (also over programs that use the mouse); "Reset pane zoom" in
  the palette goes back, Ctrl+0 and the other zoom keys stay for the window.
  Pane zooms are not saved.
- **Ask before closing running programs**: closing a pane, tab or window asks
  first while a program other than the shell runs there (`vim`, `top`, an `ssh`
  typed in the shell) and names it. A protected tab asks one question for
  both. In a pane opened for a host the connection itself is the program, so
  only something ssh put in front of it would ask.

Copying never includes text a program hid (SGR 8): hidden cells are copied as
blanks, with or without the extras.

## Rules

A rule does one thing when something happens: "when a command in an ssh pane
prints `No space left on device`, put `df -h` into the command line". Rules
are made in Settings → **Rules** (a form, no TOML needed) and live in
`$XDG_CONFIG_HOME/patina/rules.toml` (mode 600). A rule has a name, a switch,
where it applies (all panes, local or ssh panes, host patterns such as
`*.example.org`, tab groups), one trigger and one action. Every matching rule
acts. A rule Patina cannot use is switched off with the reason; nothing breaks.

**Triggers**

- Output: text or a regular expression in a command block's output, checked
  when the block ends (the first 256 KiB; without the shell integration on
  estimated blocks). Optional: exit code and a command pattern.
- Command end: the exit code (`1`, `!=0`, `1-127`) and a command pattern
  (`make*`).
- Connection: an ssh pane to a matching host was opened, closed or failed.
- Channel: new data in a plugin channel (`plugin.channel`). A plugin gets
  such an event only for a channel it may read.

Regular expressions run without backtracking (no exponential cases); a search
stops after 25 ms and very large patterns are refused.

**Actions**

- Notice, mark (block, pane or tab), show the host note.
- Suggest a command or snippet: it goes into the command line, never with
  Enter.
- Run a command after asking: the question shows the command, the pane, the
  host and LIVE for live hosts. Cancel is the default; Enter, Space and Tab
  never run it, only a click on Run or **Ctrl+Enter**. The live host warning
  still follows.
- Hand the event to a plugin with the right `rule.events`.

Only one rule command per prompt: once a rule put a command into a pane, no
other rule does until the next prompt.

**Placeholders.** The commands of "suggest" and "run" can use `{{host}}`,
`{{user}}`, `{{exit}}`, `{{match}}`, `{{g1}}` … `{{g9}}` and named regex
groups. Patina puts each value in as one single-quoted shell word, without
control characters, at most 256 characters, highlighted in the question. A
placeholder must stand as a plain word: not inside quotes, arithmetic
(`$(( ))`, `(( ))`, `$[ ]`), `[[ ]]`, `${ }` or array subscripts, not in the
arguments of `let`, `declare`, `read`, `unset` and the like, not after
`test -v`, `printf -v` or `case`, and not after `$( )`, backticks or `${ }`
inside double quotes; such a rule is refused with the reason. A value with a
backslash or a single quote builds no command at all (fish reads those
differently): nothing is suggested or asked, a notice says why.

**Automatic runs.** A rule runs its command without asking only if all of
these hold:

1. automatic runs are switched on (Settings → Rules, off by default; this
   computer only, an import switches them off),
2. the rule allows it ("May run without asking"),
3. the command stands word for word on the allow list, without placeholders,
4. the pane is not a live host, and
5. the command does not go to a broadcast.

This works in local and ssh panes. Otherwise the rule asks; for a rule that
may run without asking, the question says why it did not.

**Emergency stop.** While automatic runs are on, the header bar shows
"Automatic active". A click or **Ctrl+Shift+Z** pauses them ("Automatic
paused") and resumes them; the shortcut only applies while automatic runs are
on, otherwise the key goes to the program.

**Limits.** A cooldown per rule and pane (10 s by default, at least 30 s for
rules that may run without asking), at most 6 actions per rule and pane in 10
minutes, at most 3 automatic runs per rule and pane and 20 in all in 10
minutes (then automatic runs pause on their own). The output of a rule's own
command does not trigger that rule again.

**Rules page.** The list shows each rule with its switch, hits since start and
when it last acted; plugin rules have a pill with their origin. "Dry run"
tests a rule against a command block (the selected one in the focused pane,
else the newest) and shows the match, the placeholder values, the command and
whether it would ask or run, without doing anything. "Create rule from this
block" (block menu, palette "Command block: create rule") opens the form
filled in from a block and runs the dry run on it; nothing is saved before
"Save". The rule log (`$XDG_STATE_HOME/patina/rules.log`, mode 600, at most
2 × 256 KiB) records time, rule, pane, host, action and result, never output;
"Clear" empties it.

**Rules from plugins.** A plugin with the right `rule.suggest` can suggest up
to 8 rules. They show up on the Rules page under "Suggested by plugins"; you
accept (optionally after "Review…") or dismiss each one. An accepted rule
keeps the plugin as its origin and never runs without asking; only you can
allow that later. The system policy can forbid rules from plugins.

```toml
# rules.toml (written by Settings → Rules)
[automatic]
enabled = false
allow = ["uptime"]

[[rule]]
name = "Disk full"
panes = "ssh"
trigger = "output"
pattern = "No space left on device"
action = "suggest"
command = "df -h"
```

## Plugins

Plugins add palette commands, hosts for quick connect, snippets and a short
hint in the header; with your approval they can also fetch data from servers
you allow and share data with other plugins (see below). A plugin is a `.patina-plugin` file (a tar archive with
`manifest.toml`, `plugin.wasm` and optionally a minisign signature). It is
installed into `~/.local/share/patina/plugins/<name>/` and asks for rights,
which you grant one by one and can take back at any time:

| Right | What it allows |
|---|---|
| `palette` | commands in the command palette |
| `status` | a short hint in the header |
| `hosts` | hosts for quick connect |
| `snippets` | snippets (they never press Enter by themselves) |
| `screen.read` | read the active pane's screen when you run one of its commands |
| `pane.send` | type text into the active or the next pane |
| `network` | HTTPS requests to the servers you approved (API 2) |
| `channel.publish` | publish small data for other plugins in its own channels (API 2) |
| `channel.read` | read the channels of other plugins you approved (API 2) |
| `rule.events` | receive the events of your [rules](#rules) that name the plugin (API 2) |
| `rule.suggest` | suggest rules, which you accept one by one (API 2) |

A plugin with `screen.read` and `pane.send`, or with `screen.read` and
`network`, is marked as **powerful** everywhere. Text a plugin types into a
live pane, or into several panes (broadcast), always needs your confirmation
first; the question shows the whole text and whether Enter is pressed after it.
A plugin can send at most 4 KiB without control characters, five times in 10
seconds. `files` and `programs` are known but refused in this version.

**Network.** A plugin of API 2 lists the servers it may contact in its
manifest (DNS names, at most 8); you approve each one separately, and none is
approved until you switch it on (an update signed with the same key keeps the
servers you approved; an unsigned one or one with another key starts with all off).
The plugin itself still has no network: it answers with the requests it wants,
Patina checks each one (HTTPS to an approved server only, GET or POST, a few
allowed headers, no cookies), makes it in the background and calls the plugin
again with the responses. Certificates are checked against the system's CA
bundle, redirects are never followed, responses are limited to 64 KiB of text,
and a plugin makes at most 10 requests a minute. Every request is logged with
server, status and size, never its content. A plugin with a `refresh_interval`
is called on its own every 30 seconds to 24 hours (for example to fetch a
status). Revoking a server, switching the plugin off or removing it ends its
running exchanges: no further request is made, and nothing that comes back
afterwards (the response to a request already on its way, or the plugin's
answer) is used.

**Tokens.** A plugin that needs an API token says so in its manifest
(`[secret]`: a label, the header and the servers it is meant for). You type the
token in the plugin's details; Patina keeps it only in the system keyring
(Secret Service, such as GNOME Keyring or KWallet), never in a file. The plugin
never sees it: Patina adds it to requests to those servers only (and only to
servers you approved), and replaces it with `•••` wherever a response repeats
it. Without a keyring nothing can be stored and the plugin runs without the
token. A locked keyring asks to be unlocked only when you act (saving or removing
the token, removing the plugin, "Unlock"), never for a request in the background.
Removing the plugin removes its token (Patina tells you if it could not). The
saved token stays with an update only if the update is signed with the same key
and sends the token the same way (header, prefix) to the same servers; the review
says so. Any other install (an unsigned file, another key, a changed `[secret]`)
removes it first (if the keyring cannot remove it, nothing is installed), and you
enter a new one.

**Channels.** A plugin of API 2 can share small data with other plugins: one
that declares channels in its manifest (`[[channel]]`, at most 4) publishes
JSON values there (at most 16 KiB each, one per channel in 10 seconds), always
under its own name (`<plugin>.<channel>`). Another plugin lists the channels it
reads (`reads`), and you approve each one in the review or in its details; they
start switched on, since reading shares nothing with the outside, and an update
keeps the ones you switched off. Channels live in memory only and go when their
plugin stops. Only the answers of background calls (status and refresh) may
publish, never a command, so what a pane shows cannot flow into a channel.
Publishing is logged with the size, reading with the number of new values,
never the data. Reading adds no way out: what a plugin can do with the data
is still limited by its other rights.

Plugins run as WebAssembly in a sandbox (Wasmtime): no system interface at all
(no WASI, no imports: no files, no network, no programs), a fresh instance per
call, a memory limit (32 MiB), a CPU budget per call and a time limit (a call
is stopped after 2 seconds). A plugin that keeps failing is stopped. Patina uses Wasmtime directly rather than a
plugin framework such as Extism: plugins exchange plain JSON through two
exported functions, so no host functions are needed at all. Every plugin action is logged (time, plugin,
right, pane; never the text) in `plugins.log` in the state folder.

* `patina --no-plugins` (or `PATINA_NO_PLUGINS=1`) starts a separate Patina
  without any plugin (safe mode).
* `patina --check-plugin file.patina-plugin` checks a plugin file (format,
  manifest, signature, module) and calls it once, without installing it. The
  requests it asks for are checked against its servers but never sent, and no
  token is read.
* `[plugins] enabled = false` switches all plugins off.

Unsigned plugins get a strong warning; a signed plugin's key is remembered at
the first install, and a later version signed with another key is called out.
The signatures of manifest and module are bound to each other, so parts of
different versions cannot be combined.

### Installing and managing plugins

Settings → **Plugins**:

* **Install from file**: enter the path of a `.patina-plugin` file and press
  "Load" (on X11 you can also drop the file on the window). Nothing is
  installed yet: a review shows the title, author, version, the signature and
  each right with a switch. `screen.read`, `pane.send` and `rule.events` start switched off,
  and so does each server the plugin may contact; the channels of other
  plugins it reads start switched on.
  A plugin that is not signed, or whose signing key changed, can only be
  installed after ticking "I trust this plugin" (or "I trust the new key").
* **Installed plugins**: each with its version, state (running, off, failed,
  suspended) and an on/off switch; "Unsigned" and "Powerful plugin" are marked.
  Select one to change its rights, servers and channels, set, change or remove its token,
  see its key and folder, or remove it (its key stays remembered).
* **Activity**: the newest entries of the action log (time, plugin, right,
  pane, result, and server, status and size of network requests and whether
  the token went along; never any content), with "Clear".

### Writing plugins

[examples/plugins](examples/plugins/README.md) has four example plugins (a host
source that also suggests a rule; a palette command that sends the selection to the next pane; and, for
plugin API 2, `alarm-feed`, which fetches open alarms from a server with an API
token and publishes them in a channel, and `alarm-hint`, which reads that
channel and shows a hint in the header), a small Rust SDK and `pack.sh`. In
short:

```sh
cd examples/plugins
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
./pack.sh hosts-list target/wasm32-unknown-unknown/release/hosts_list.wasm hosts-list.patina-plugin
patina --check-plugin hosts-list.patina-plugin
```

Pass a minisign key pair to `pack.sh` to sign the plugin. The README there
describes the manifest, the JSON calls (including requests, tokens, channels,
rule events and rule suggestions) and the module interface (any language that compiles to WebAssembly
without imports works).

## Settings

Open with the gear in the title bar, the context menu entry "Settings" or
Ctrl+Comma. Changes apply immediately and are written to the
[configuration file](#configuration-file). Long lists (snippets, layouts, host
lists) scroll in a box of their own; like the shortcut list, they build only
the rows near the visible part, so thousands of entries stay smooth.

| Page               | Option                 | Values (default first)                              |
|--------------------|------------------------|-----------------------------------------------------|
| General            | Language               | Automatic, English, Deutsch                         |
| General            | Check for updates automatically | on / off                                   |
| General            | Check for updates now  | button: one check at once, the result shows below it (also with the automatic check off) |
| General            | Restore session        | on / off                                            |
| General            | One Patina for all windows | on / off (see [One Patina, dropdown window](#one-patina-dropdown-window)) |
| General            | Dropdown window        | height, width, screen, always on top, hide when another app gets the focus |
| General            | Animations             | on / off (subtle fades; also off when GNOME animations are off or `PATINA_NO_ANIMATIONS=1`) |
| Appearance         | Colour scheme          | Patina Dark, Patina Light, Follow system, the other built-in schemes and your own (see [Colour schemes](#colour-schemes)) |
| General            | Log level              | info (error, warn, info, debug, trace; `PATINA_LOG` wins) |
| Appearance         | Font                   | bundled JetBrains Mono, or DejaVu Sans Mono / an installed monospace font |
| Appearance         | Font size              | 14 (8 to 32)                                        |
| Appearance         | Interface size         | 100 % (70 to 200 %): bars, buttons, dialogs; the terminal text keeps its own size (HiDPI scaling comes from the desktop). − and + step by 10; a typed value applies on Enter or when the field is left (Escape or an invalid value keeps the old one) |
| Appearance         | Background opacity     | 100 % (30 to 100 %): below 100 the terminal area is see-through, see [Transparency](#transparency) |
| Appearance         | Blur behind the terminal | off / on (KDE Plasma on Wayland only)             |
| Terminal           | Cursor shape           | Block, Beam, Underline                              |
| Terminal           | Cursor blink           | off / on                                            |
| Terminal           | Scrollback lines       | 10000 (0 to 100000)                                 |
| Terminal           | Shell integration      | on / off (command blocks; takes effect for new panes) |
| Terminal           | Notify when long commands finish | on / off: a notice in the window and a tab mark (see [Notifications](#notifications)), and the minimum duration in seconds (10; 1 to 3600) |
| Terminal           | Also as a desktop notification | off / on (`notify-send`; local panes with the shell integration only) |
| Terminal           | Copy on select         | off / on (also copies to the clipboard; the primary selection is always set) |
| Terminal           | Highlight user@host    | on / off (see [user@host in the prompt](#userhost-in-the-prompt)) |
| Terminal           | Show images            | on / off (kitty graphics, Sixel; see [Images](#images)) |
| Terminal           | Also in ssh panes      | off / on (only with images on)                      |
| Terminal           | Recording folder       | empty = `$XDG_DOCUMENTS_DIR/patina-protokolle`; or an absolute path (see [Recording output](#recording-output)) |
| Terminal           | Delete recordings after | off / 1 to 365 days (off; see [Recording output](#recording-output)) |
| Profiles           | list, editor           | new, duplicate, delete; name, shell, arguments, start directory, colour scheme, variables; use for new tabs (see [Profiles](#profiles)) |
| Snippets           | list, editor           | new, duplicate, move, delete; name, description, text with `{{placeholders}}`, send Enter; show in: host names, host lists or groups, profiles, local panes (see [Snippets](#snippets)) |
| Hosts & Broadcast  | Sources                | SSH config, host lists, history, Teleport: each on / off (Teleport is only asked when `tsh` is installed and logged in) |
| Hosts & Broadcast  | Hosts per tab          | 12 (1 to 64)                                        |
| Hosts & Broadcast  | Layout                 | Grid, spread over tabs; All in one tab              |
| Hosts & Broadcast  | Keep panes open when a connection ends | on / off (off: a host pane closes when ssh/tsh ends) |
| Hosts & Broadcast  | Broadcast on for opened groups | on / off                                    |
| Hosts & Broadcast  | Live host pattern      | `-live-`, comma-separated (see [Live hosts](#live-hosts)); a test field shows whether a name counts as live |
| Hosts & Broadcast  | Commands that need confirmation | built-in list, one per line; "Reset to defaults" |
| Hosts & Broadcast  | History                | number of entries; "Clear history" (asks first)     |
| Hosts & Broadcast  | Host lists             | new, edit (name, user: none / own / other, hosts with optional `user@host`, only on this device), delete (asks first) |
| Hosts & Broadcast  | Host notes             | one per line, "Save notes" / "Revert notes" (see [Host notes](#host-notes)) |
| Hosts & Broadcast  | Saved broadcast selections | add, edit (name, hosts, patterns), delete (see [Saved selections and the broadcast history](#saved-selections-and-the-broadcast-history)) |
| Hosts & Broadcast  | Broadcast input line   | Compare outputs after input line commands: on / off (see [Comparing the outputs](#comparing-the-outputs)); Keep the broadcast history after a restart: off / on; "Clear broadcast history" |
| Performance meter  | values, order, thresholds, interval, VPN by type, VPN names | off; see [Performance meter](#performance-meter) |
| Extras             | copy, paste, hosts, display and control | each off / on (see [Extras](#extras)) |
| Keyboard shortcuts | all actions above      | change by pressing the new keys (Backspace: no shortcut); conflicts are reported; reset one or all |
| Rules              | Automatic runs, allow list, rules, rule log | automatic runs off; rule list with form editor and dry run, suggestions of plugins (see [Rules](#rules)) |
| Plugins            | Plugins                | on / off (off: no plugin is loaded); install from file, installed plugins with their rights, servers, channels and token, activity (see [Plugins](#plugins)) |
| Export & Import    | Export, Import         | areas and file; preview of the changes, Merge or Replace per area (see [Export and import](#export-and-import)) |
| Policy             | –                      | read only: what the [system policy](#system-policy-administrators) holds, or that there is none |

The live host pattern and the command list are applied after a short pause
in typing, when you switch pages or when you close the dialog. Host lists and
notes (`$XDG_CONFIG_HOME/patina/hosts.toml`) and the history
(`$XDG_STATE_HOME/patina/host-history.json`) are separate files, mode 600:
Save, Delete and Clear write them at once. Before a save rewrites a
`hosts.toml` with content Patina cannot keep (comments, unknown keys or
tables, lists without a name or with a duplicate name, notes it drops), the file is first
copied to `hosts.toml.bak`, as for `config.toml`.

"Follow system" reads the desktop's `color-scheme` from the XDG desktop
portal (`org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`:
dark, light or no preference) and then listens to its change signal, so a
switch on the desktop shows at once. Both go through `gdbus` (part of GLib; a
local process with a fixed argument list, no shell), which runs only while
something follows the system. "No preference" (what GNOME reports for its
light style) is decided like `default` below. Without a portal (or without
`gdbus`) Patina asks `gsettings` for `color-scheme` (`prefer-dark`,
`prefer-light`), then looks at `$GTK_THEME`. If `color-scheme` is `default`
(what GNOME Settings writes for "Light"), the `gtk-theme` setting decides: a
name containing "dark" means dark, any other name light. Without any of these
hints it falls back to dark. Without a portal Patina asks again every 30
seconds in the background while "Follow system" is selected; a failed or slow
call changes nothing. With a fixed scheme nothing is checked.

A shortcut must include Ctrl or Alt (F1 to F12 are exempt). Not assignable:
Escape, Enter, Alt+C (search bar) and, without Shift/Alt, Ctrl plus a letter,
Space, 2 to 8 or one of `@ [ \ ] ^ / ?` (terminal control codes such as
Ctrl+C). Ctrl+Shift with a symbol that produces a control code (Ctrl+Shift+-
is Ctrl+_, undo in readline) always goes to the terminal.

## System policy (administrators)

An administrator can limit Patina for every user of a machine with
`/etc/patina/policy.toml`: switch plugins off or allow only plugins signed
with certain keys, never grant some plugin rights (for example network or
screen reading), limit the servers plugins may reach, forbid running rule
commands without asking, forbid rules from plugins, and let Patina only
announce updates (or not check at all). The policy wins over the user's
settings; what it holds is greyed out with "Set by the system policy", and
Settings → Policy shows what applies.

- Start from the commented example: `packaging/policy.example.toml`
  (installed as `/usr/share/doc/patina/policy.example.toml`). As it stands it
  changes nothing.
- The file must be owned by root and writable only by root (`chmod 644`), and
  so must `/etc` and `/etc/patina`; no symbolic links (on NixOS set
  `mode = "0644"` for the `environment.etc` entry, which copies the file).
  Otherwise Patina ignores it and says so.
- If the file cannot be read or a line is not understood, Patina uses its
  strictest settings until it is fixed.
- Run `patina --check-policy` after every change: it prints what applies and
  every problem (exit code 1 if there is one). `patina --check-policy draft.toml`
  checks a draft before it goes to `/etc`.
- Patina reads the policy when it starts: changes apply from the next start.
- It limits Patina, not the user (see [SECURITY.md](SECURITY.md#system-policy)).

## Export and import

Settings → **Export & Import** takes your setup to another computer, or keeps
a copy of it.

**Export**: switch on the areas you want (Settings & shortcuts, Snippets,
Rules, Layouts, Host lists & notes, Saved broadcast selections, Own color schemes,
Plugins and their rights), check the file name (suggested:
`~/patina-export-<date>.patina-export`) and press "Export". The result is one
`.patina-export` file: a tar archive with plain text inside
(`patina-export.toml` first, then `config.toml`, `snippets.toml`,
`rules.toml`, `layouts.toml`, `hosts.toml`, `broadcast-selections.json`, `themes/<name>.toml`,
`plugins/<name>.patina-plugin` and `plugins/<name>.grants.toml`). It is
written with mode 600, never over an existing file and never through a link;
the folder must exist and is left as it is. An export is at most 64 MB.

Never exported: the session, histories, secrets, host lists marked "Only on
this device" (and the notes of hosts only those lists hold), the signing keys
you trusted, the plugins' action log, the rule log and the settings that belong to this
computer: font size, interface size, blur, log level, recording folder,
dropdown screen, meter hardware, VPN names, the switch of automatic rule runs
(always written as off) and the environment variables of profiles.
The hosts of lists marked "Only on this device" stay out of the other areas
too: a layout with a pane on such a host is left out, so is a rule that names
such a host or list, a snippet loses
those list and host names in where it is offered, and a saved broadcast
selection loses those hosts, also where a pattern names one (each is left out
if nothing else is left). The page says how many, and names a plugin that
cannot be read and is therefore left out.

**Import**: enter the path of an export file and press "Load" (on X11 you can
also drop the file on the window). Nothing changes yet. For each area the page
shows what an import would do (new, changed, removed, unchanged); "Show
changes" lists the entries, and settings worth a second look (the live host
pattern, the commands that ask before broadcast, keeping the broadcast
history after a restart, the plugins switch, the update check, desktop
notifications, a profile's shell or arguments) are marked "Check": they are
always listed, first, and the area shows how many there are. If "Replace"
would remove profiles that have environment variables, the page says so. Each
area can be switched off, and imported with:

* **Merge** (the default): entries of the file are added or replace the ones
  with the same name; everything else stays.
* **Replace**: the area becomes what the file holds; for the own color
  schemes this removes the files the export does not have.

In both modes the settings of this computer keep their values, and host lists
marked "Only on this device" stay, with their notes. An area the file holds
but this computer cannot take (an unreadable `hosts.toml` or
`broadcast-selections.json`, no folder for it)
is shown as "Unusable" with the reason.

Before anything is changed, Patina saves the areas the import touches as an
export file in `~/.local/state/patina/backups/`
(`before-import-<time>.patina-export`; the newest five are kept, mode 600 in
a folder with mode 700). Import that file with "Replace" to go back. It also
holds all host notes, those of hosts in lists marked "Only on this device"
included. Like every export file it lacks the settings of this computer and
the environment variables of profiles, so when the settings are imported the
whole `config.toml` is saved next to it as `before-import-<time>.config.toml`
(also the newest five, mode 600). A backup never replaces an older one (a
second one in the same second gets `-2` after the time). If the backup cannot be written, nothing is
imported. Settings, snippets and layouts are then saved like any other change
in the settings. A color scheme file the backup does not hold (one Patina
cannot use, or a link) is never written over or removed; the preview and the
page name it.

Plugins are never installed by an import. Each plugin of the file that is new
or differs from the installed one opens the usual install review on the
Plugins page, one after another: the signature is checked, an unsigned plugin
needs "I trust this plugin", and every right is confirmed again. The review
names the rights, servers and channels the other computer allowed. Only rights
that are on by default and were granted on the other computer start switched
on; `screen.read` and `pane.send` always start off, and so does every server
(network access is approved again, server by server), except for an update
signed with the installed version's key: servers approved here and on the
other computer stay on. Of the channels of
other plugins, those it was allowed to read there start switched on. API
tokens are never exported: they stay in the keyring of each computer. "Cancel" leaves a plugin out,
and the next one follows. Opening another plugin file for review meanwhile
leaves the imported plugin out, with a notice.

An export file is read strictly: size limits for the file and each part, only
known names, no links or folders, every part checked by the reader of the file
it stands for. The reader is fuzzed in CI.

## Configuration file

`$XDG_CONFIG_HOME/patina/config.toml`, by default
`~/.config/patina/config.toml` (directory mode 700, file mode 600). The file
is created when a setting is first changed; you can also write it by hand. It
uses a small subset of TOML: `[tables]`, `[[arrays of tables]]` (for
[profiles](#profiles)), strings, booleans, numbers, arrays
of strings (also over several lines, trailing comma allowed) and `#` comments.

```toml
version = 1

[general]
language = "auto"          # "auto", "en", "de"
check_updates = true
restore_session = true
single_instance = true     # a second start opens a window in the running Patina
on_start = "session"       # "session", "layout", "both"; see Saved layouts
start_layout = ""          # name of the start layout
animations = true          # subtle fades; see Troubleshooting
default_profile = ""       # name of the profile for new tabs; empty = built-in Default
log_level = "info"         # "error", "warn", "info", "debug", "trace"; PATINA_LOG overrides

[appearance]
scheme = "patina-dark"     # "system", a scheme id (see Colour schemes) or "custom:<file name>"
# font_family = "DejaVu Sans Mono"   # unset = bundled JetBrains Mono
font_size = 14.0           # 8 to 32; also the zoom level
ui_scale = 100             # interface size in percent, 70 to 200
background_opacity = 100   # terminal area in percent, 30 to 100 (below 100: see-through)
blur = false               # blur behind a see-through window (KDE Plasma on Wayland only)

[terminal]
cursor_shape = "block"     # "block", "beam", "underline"
cursor_blink = false
scrollback_lines = 10000   # 0 to 100000
copy_on_select = false
highlight_user_host = true # prompt's user@host in bold colour, label in the pane header
images = true              # kitty graphics and Sixel images (see Images)
images_ssh = false         # ... also in panes of hosts and with ssh/tsh in the foreground

[shell]
integration = true         # command blocks via OSC 133, for plain bash/zsh/fish

[notifications]
enabled = true             # notice in Patina + tab mark when a long command ends out of sight
desktop = false            # also a desktop notification (notify-send)
finished_after_secs = 10   # 1 to 3600

[recording]
folder = ""                # empty = $XDG_DOCUMENTS_DIR/patina-protokolle; or an absolute path / ~/...
keep_days = 0              # delete recordings older than this many days; 0 = never (0 to 3650)

[dropdown]                 # the window of `patina --toggle`
height = 40                # percent of the screen, 10 to 100
width = 100                # percent of the screen, 20 to 100
screen = "follow"          # "follow" (the last Patina window's), "primary", "1" to "8"; X11 only
always_on_top = true       # X11 only
hide_on_unfocus = false    # hide when another app gets the focus

[plugins]
enabled = true             # false: no plugin is loaded

[meter]                    # performance meter in the title bar
enabled = false
interval_ms = 2000         # 500 to 60000
items = ["cpu", "load1", "ram", "net", "vpn", "clock"]   # order = shown order
# more: cpu_cores cpu_freq load5 load15 swap psi_cpu psi_mem psi_io "net:<interface>"
#       disk disk_fill temp fan gpu gpu_temp battery uptime clock_other self_cpu self_ram ssh
clock = "utc"              # "utc" or "local"; clock_other shows the other one
vpn_interfaces = ["cscotun*", "tun*", "vpn*", "wg*"]
vpn_by_type = true         # also tun/tap and WireGuard interfaces, whatever their name
vpn_names = ["wg0=Firma"]  # display names "<interface or pattern>=<name>" (this computer only)
net_interfaces = []        # for "net"; empty = the physical interfaces
mount = "/"                # for disk_fill
thresholds = ["cpu=70,90"] # "<item>=<warn>,<critical>"; only the ones you change

# [[profile]] entries and general.default_profile: see the Profiles section

[keys]                     # only overrides; chord = ctrl/shift/alt + key
new_tab = "ctrl+shift+t"
open_settings = "ctrl+comma"

[hosts]
ssh_config = true
lists = true
history = true
teleport = true
per_tab = 12               # 1 to 64
layout = "distributed"     # "distributed", "single_tab"
keep_ended_connections = true

[broadcast]
groups_default = true
live_pattern = "-live-"
confirm_commands = [
    "rm -rf",
    "reboot",
    # ...
]
history_file = false       # keep the broadcast history across restarts
compare_outputs = true     # compare the outputs of input line commands

[extras]                   # all off by default; see Extras
clean_paste = false        # typographic quotes, dashes and odd spaces become plain ones when pasting
putty_mode = false         # select = copy, right click = paste, Shift+right click = menu
ctrl_click_hosts = false   # Ctrl+click a host name or IP: quick connect filled in, never connects
word_boundaries = "default" # "default", "hosts" (host names with - and . whole), "custom"
dim_inactive_panes = false # dim the panes without the focus (dim_strength = 10..70, default 30)
confirm_close_running = false # closing asks while a program other than the shell runs
```

| Key                          | Default         | Meaning                                              |
|------------------------------|-----------------|------------------------------------------------------|
| `hosts.ssh_config`           | `true`          | Offer hosts from `~/.ssh/config`                     |
| `hosts.lists`                | `true`          | Offer hosts from your own host lists                 |
| `hosts.history`              | `true`          | Offer hosts you opened before                        |
| `hosts.teleport`             | `true`          | Offer Teleport hosts (`tsh ls`, only when logged in) |
| `hosts.per_tab`              | `12`            | Hosts per tab when a group is opened (1 to 64)       |
| `hosts.layout`               | `"distributed"` | `"distributed"`: even grid, spread over several tabs beyond `per_tab`; `"single_tab"`: all in one tab |
| `hosts.keep_ended_connections` | `true`        | A host pane stays open when ssh/tsh ends, with Reconnect (R) and Close (Enter); `false`: it closes like a shell |
| `broadcast.groups_default`   | `true`          | Broadcast is on for a freshly opened group           |
| `broadcast.live_pattern`     | `"-live-"`      | Which hosts are live, see [Live hosts](#live-hosts); `""` = none |
| `broadcast.confirm_commands` | built-in list   | Commands that ask before they run on a live host; `[]` = none |
| `broadcast.history_file`     | `false`         | Also keep the broadcast history in a file, so it survives a restart |
| `broadcast.compare_outputs`  | `true`          | Compare the outputs after an input line command to two panes or more |

- `version` is the schema version (currently `1`).
- `[keys]` maps an action id (last column of the shortcut table) to a chord
  such as `"ctrl+shift+t"`, `"ctrl+pageup"`, `"alt+left"`, `"ctrl+comma"`;
  an empty value (`""`) means no shortcut (versions before 0.8 read it as an
  invalid chord and use the default). Case-insensitive. Modifiers: `ctrl`, `shift`, `alt`. Keys: letters, digits,
  `comma`, `period`, `plus`, `minus`, `slash`, `backslash`, `semicolon`,
  `quote`, `bracketleft`, `bracketright`, `backtick`, `left`, `right`, `up`,
  `down`, `pageup`, `pagedown`, `home`, `end`, `insert`, `delete`,
  `backspace`, `space`, `tab`, `enter`, `escape`, `f1` to `f12`, and any
  other single character of the layout (`ctrl+#`, `ctrl+<`). With symbols
  and digits Shift is ignored.
- Changes made to the file while Patina runs take effect within about two
  seconds, no restart needed.
- Patina never crashes on a bad file. A missing or invalid value falls back
  to its default (when the file is reloaded while running, an invalid value
  keeps its current value), numbers out of range are limited, and a hint
  appears in the notice bar. The same applies to unknown settings, reserved
  or duplicate shortcuts. Files larger than 1 MiB are ignored.
- When Patina saves (zoom, settings dialog) over a file it could not fully take
  in (not UTF-8, larger than 1 MiB, lines it cannot parse, unknown settings or
  sections, duplicates, a newer `version`, or comments of your own: Patina
  writes the file anew and keeps only its own header), it first copies that file to
  `config.toml.bak` (mode 600) and says so in the notice bar. A backup made
  during the current run is never overwritten: if the file needs another one,
  the save is refused with a notice until you fix the file or move the backup
  away. Invalid values of known settings need no backup.
- Without `confirm_commands` the built-in list applies: `rm -rf`, `reboot`,
  `shutdown`, `poweroff`, `halt`, `init 0`, `init 6`, `systemctl`
  `stop`/`restart`/`disable`/`reboot`/`poweroff`/`halt`, `dnf`/`yum`
  `remove`/`erase`, `apt`/`apt-get` `remove`/`purge`, `zypper remove`, `mkfs`,
  `wipefs`, `dd`, `kill -9 1`, `kill -9 -1`.

### Live hosts

A host is live when its name matches `live_pattern`: comma-separated entries,
case is ignored. An entry with `*` or `?` must match the whole name
(`prod-*`); an entry without them matches anywhere in the name, dashes
included: `-live-` matches `dns-live-01`, but not `dns-live01` or
`live-dns-01`.

Live panes are marked permanently: a red "LIVE" pill in the header row above
the terminal, and a red dot in front of the tab title. When
`live_pattern` changes, every open host pane is checked again.

Before a command from `confirm_commands` runs on a live host, Patina asks:
"Run “rm -rf /tmp/x” on 2 live hosts?", with up to five host names. This
also applies with broadcast off (a single live pane), and when a broadcast
mixes live and other panes (one question for all). A pane counts as live
when Patina shows it as live: opened as a live host, or its host, the
ssh/tsh started in its shell or the host its prompt shows matches the
pattern (the red label, the LIVE mark, the red count of the input line).
Other panes never ask. Rules are compared word by word after stripping `sudo`, `env`,
`nohup` and similar; options may come in any order or bundled (`rm -rf` also
catches `rm -fr`, `rm -r -f`, `rm --recursive --force`), and every command of
a line joined with `;`, `&&`, `|` and so on is checked.

- Cancel is the default: Enter, Esc or a click beside the dialog cancel. Only
  the "Run" button or Ctrl+Enter sends the command.
- Typing: the Enter key is held back. Cancel drops just that key, so the
  command stays unsent on the shell's line (edit it, or clear it with Ctrl+C).
- Input line: Cancel keeps the text in the input line.
- Paste: a paste with a line break whose lines contain a dangerous command
  asks too. Into several panes, the same dialog also says "Paste 3 lines into
  4 panes?"; there is only one question. Text after the last line break is
  checked when you press Enter.

The input line of a broadcast is checked reliably. For typing directly into a
pane, Patina keeps its own copy of the line per pane, fed with exactly what is
sent to that pane. This is a best effort: it only sees the keys, not the
shell. After cursor movement, history (Up/Down, Ctrl+R), Tab completion or
editing in the middle of the line it no longer knows the exact line and only
checks the part it knows (the dialog then says so). It also cannot tell
whether a shell prompt is waiting at all; while a full-screen program (vim,
less) is shown, nothing is checked. This is a safety net against slips, not a
protection.

## Session

Patina remembers the windows (with their size and whether they were
maximised), their tabs (order and active tab), the split
layout including
the divider ratios, the working directory, name and profile name of each pane, and the
title of group tabs (see [Groups and broadcast](#groups-and-broadcast)).
Screen contents are never saved.

Host panes and groups are saved too: per pane the host, the user and ssh or
tsh, per group its name, how it is spread over tabs and which panes are
excluded from broadcast. Never passwords or commands. They come back
disconnected: each host pane shows its host with "Connect" (Enter) and, in a
group, "Connect all"; nothing connects by itself, and broadcast starts off. A saved host or user name that
fails the usual checks turns that pane into a plain shell; a group whose
saved tabs do not fit together comes back as plain tabs.

The state is written to `$XDG_STATE_HOME/patina/session.json`, by default
`~/.local/state/patina/session.json` (directory mode 700, file mode 600),
when you close the window, when Patina is ended with SIGTERM or SIGHUP (for
example at logout; a second signal two or more seconds later ends a Patina
that hangs at once) and every few seconds while something changes. At
the next start it is restored if "Restore session" is on. A directory that no
longer exists falls back to your home directory; an unreadable or foreign
file is ignored and a single fresh tab opens. Closing the last pane with
`exit` does not overwrite the saved session with an empty one. Only the first
Patina process restores and saves the session (a lock file `session.json.lock`
next to it tells them apart). Starting Patina again normally opens a window in
the running one (see [One Patina, dropdown window](#one-patina-dropdown-window));
a separate Patina (`--new-instance`, or with **One Patina for all windows** off)
opens a single fresh tab and leaves the saved session alone. Up to 256 tabs
are restored; a tab with more than 256 panes or splits nested deeper than 100
levels is left out.

Closing windows one after another removes them from the session one after
another, as in a browser: the next start brings back the windows that were
open when the last one closed. Versions before 0.8 open all saved tabs in one
window.

## Languages

English and German. The language follows the system locale (the first non-empty of
`LC_ALL`, `LC_MESSAGES`, `LANG` decides; anything but German means English) and can be
overridden under Settings, General, Language.

## Security

- OSC 52 (clipboard access by programs) is disabled.
- Window titles from escape sequences are taken as plain text and truncated.
- Pasted text loses escape and other control characters (all but tab, line
  feed and carriage return), with or without bracketed paste.
- Links open only if they are `http` or `https`, and without a shell. Links sent by programs show their
  real target on hover and need a confirmation if the text pretends another address, or if the
  text is too long (or cut) to be checked.
- Clickable host names (an [extra](#extras), off by default) only fill in the
  quick connect; nothing connects without Enter.
- The socket of the running Patina (see
  [One Patina, dropdown window](#one-patina-dropdown-window)) accepts only your
  own user and only two requests: open a window, show or hide the dropdown.
- Network only for the update check (HTTPS, GitHub only, signed packages) and
  for requests of plugins to servers you approved one by one (HTTPS only, see
  [Plugins](#plugins)); no telemetry. Patina never sends screen contents
  anywhere by itself; a plugin with screen reading and network access could,
  which is why it is marked as powerful.
- The configuration, session, host list and history files have mode 600 in
  directories with mode 700 and are written atomically. They are read
  defensively (size limits, no code is ever executed from them).
- Recording output is started only by you, per pane, and writes private files
  (mode 600) that never overwrite or follow links; the log can contain
  sensitive data (see [Recording output](#recording-output)).
- Desktop notifications are off by default. When switched on, they send the
  program name, exit code and duration of a finished command (never arguments or
  output) to `notify-send`, started without a shell, and only for local panes
  (see [Notifications](#notifications)).
- Profiles never go through a shell, expand nothing and refuse environment
  variables that load code or disturb the shell integration; they are stored
  in plain text, so keep secrets out of them (see [Profiles](#profiles)).
- Snippets are text you wrote; they take the path of a paste (broadcast
  question, live host guard, bracketed paste), a typed value can never add a
  line break or control character, they are stored in plain text (keep
  secrets out) and never logged (see [Snippets](#snippets)).
- Images (kitty graphics, Sixel; see [Images](#images)) are decoded within
  fixed limits on size and memory, only from data sent in the output (never
  from a file or shared memory), and are off for ssh panes (tmux and screen
  count as ssh) unless you turn them on. Answers to programs are fixed texts
  with numbers.
- The performance meter (off by default, see
  [Performance meter](#performance-meter)) reads only `/proc` and `/sys` of
  this computer, starts no program and uses no network; only NVIDIA GPU
  values load the driver's library `libnvidia-ml.so.1`.
- The prompt's `user@host` (see [user@host in the prompt](#userhost-in-the-prompt))
  is read from the screen text only; it colours the text and the header label;
  nothing in the output triggers anything (a click on the label only copies the
  host name, never through OSC 52).
- Rules (see [Rules](#rules)) are made by you or accepted by you from a
  plugin's suggestion. Output alone never sends anything: a suggested command
  waits in the command line, a run asks first, and only a command from your
  allow list, without placeholders, runs without asking (never on a live host
  or into a broadcast; Ctrl+Shift+Z pauses it). Values from the output are
  quoted for the shell and refused where quoting would not protect them.
- Plugins (see [Plugins](#plugins)) run as WebAssembly without any access of
  their own (no files, network or programs); Patina makes HTTPS requests for
  them only to servers you approved, and only with the rights you grant;
  text they type into live panes or several panes needs your confirmation.
  `patina --no-plugins` starts without them.
- Hosts: `ssh` and `tsh` run as separate programs, started directly (never
  through a shell) with `--` before the host. Host and user names are checked
  strictly (letters, digits, `.`, `-`, `_`; never starting with `-`). No
  passwords, keys or tokens are stored. Teleport is only asked when `tsh` is
  installed and logged in, with a time limit.

To report a vulnerability, see [`SECURITY.md`](SECURITY.md).

## Crash reports and log

Both live in Patina's state folder: `$XDG_STATE_HOME/patina/` (default
`~/.local/state/patina/`), folder mode 700, files mode 600. Nothing is sent
anywhere and nothing is uploaded; Patina has no crash-reporting service.

- **Crash report.** If Patina panics (in any thread) it writes
  `crash-<UTC time>.txt` there: Patina version and build, platform, kernel and
  distribution name, time, thread name, the panic location and a backtrace, plus
  the panic message if it is a fixed text written in the program (messages that
  were put together at run time may hold data and are replaced by "formatted
  message omitted"). It does **not** contain screen or terminal contents, environment
  variables, host names, settings, command lines or your home directory (shown as
  `~`), and it is cut at 64 KB. The 10 newest reports are kept. At the next start
  a quiet bar says "Patina closed unexpectedly last time" with the file's path
  ("Copy path" puts it on the clipboard); closing the bar remembers that you saw
  it (`crash-acknowledged` in the same folder). Attach the file to a bug report if
  you like, after reading it.
- **Log.** `patina.log` (rotated: at most 5 files of 1 MB, `patina.log.1` to `.4`)
  holds a few lines about start-up, config files that could not be read, the
  session restore, the shell integration and failed notifications, plus errors of
  the GUI libraries. It never holds terminal output, typed text, commands,
  clipboard contents, environment variables or the host names of connections;
  paths show the home directory as `~`. The level is set in Settings → General
  (`[general] log_level`, applied at once) and by the environment variable
  `PATINA_LOG` (`error`, `warn`, `info`, `debug` or `trace`), which wins over the
  setting. The default is `info`.

## Troubleshooting

The log is `patina.log` in the state folder (see *Crash reports and log*);
`PATINA_LOG=debug patina` writes more detail into it.

`PATINA_DEBUG_KEYS=1 patina` prints every keyboard event and the shortcut it
maps to on stderr. Only use it for diagnosis: typed text appears in the output.

`PATINA_NO_ANIMATIONS=1 patina` switches the subtle fades (overlays, tabs) off,
whatever the setting says. They are also off when the system turns animations
off (`gsettings get org.gnome.desktop.interface enable-animations` is `false`;
asked at startup and at most once a minute when an animation would start).
Nothing ticks while no animation runs.

## Roadmap

Where Patina is heading: [ROADMAP.md](ROADMAP.md).

## How Patina is built

Patina is developed with AI assistance (Claude Code). The maintainer plans the
features, makes the decisions, reviews the changes and tests them. The checks in
CI (tests, test coverage, stress tests, a performance comparison with earlier
releases, clippy, rustfmt, cargo-deny, cargo-audit, fuzzing; see
[`SECURITY.md`](SECURITY.md)) run on every change.

## License

GPL-3.0-or-later, see `LICENSE`. Licenses of the crates used: `THIRDPARTY.md`.

The plugin SDK and the example plugins in `examples/plugins` are licensed under
`MIT OR Apache-2.0` (see `examples/plugins/LICENSE-MIT` and
`examples/plugins/LICENSE-APACHE`), so plugins written with the SDK can use any
licence.

## Font

All fonts are bundled (`assets/fonts`, static files; no network access):
Inter for the interface, JetBrains Mono as the default terminal font (ligatures
are off: terminal text is drawn with basic shaping), and DejaVu Sans Mono as a
selectable alternative. Licenses (SIL OFL 1.1 / Bitstream Vera): `LICENSE-Inter.txt`,
`LICENSE-JetBrainsMono.txt`, `LICENSE-DejaVu.txt`; see `THIRDPARTY.md`.

## Known limits

Deliberate choices and limits of the toolkit or the desktop. Most of them are
also described where the feature is.

* Screen contents are never saved (by design).
* Live hosts: the warning while typing directly into a pane is best effort; the
  broadcast input line is checked reliably, see [Live hosts](#live-hosts).
* Without shell integration, old output and a bare `$ ` arriving at once can look
  like a prompt, see [user@host in the prompt](#userhost-in-the-prompt).
* Prompts without user@host (such as Starship's `❯`) get no colour; a prompt
  that arrives in two parts may stay grey instead of red, never green.
* With bash older than 5.1, `source ~/.bashrc` a second time loses the prompt
  marks.
* Any program in a pane can write prompt marks (OSC 133) or print a prompt. They
  only drive command blocks, the notice that a command ended, local desktop
  notifications and the triggers of your rules; panes of live hosts stay red.
* Any program in a pane can print text your output rules react to. Keep the
  allow list for automatic runs to harmless commands.
* The shell integration is left out when `~/.local/state` is writable by the
  group or others (no integration rather than a file others could change).
* Command blocks vanish when a change of the pane's width rewraps the lines
  (only a running command is kept); commands inside an ssh session started
  from a local shell stay one block.
* "Run again" refuses a command recalled from the history when a right prompt
  hides where it ends; copy it instead.
* Ctrl+Shift+? does not open the shortcut overview on layouts with `?` on
  AltGr; F1 does.
* **Start layout + session**: changes to the start layout's tabs are not kept.
* user@host stays undimmed in panes excluded from broadcast.
* A program's cursor shape wins over the cursor setting while the program runs.
* While a program uses the mouse, Ctrl+click on links and hosts goes to the
  program; Ctrl+Shift+click opens them.
* Search highlights can lag about 0.1 s behind fast output.
* The command palette matches generously, forgets recently used commands at a
  restart (on purpose) and shows no icons.
* Snippets: at most 200, each at most 8 KB with 12 placeholders; the file is
  a TOML subset (no `"""` strings, use `\n` and `\t`).
* The link check also asks for harmless link texts that look like a host name
  (`README.md`).
* Hosts with non-ASCII letters are compared in lowercase punycode without full
  IDNA normalisation; such links always ask.
* The link underline uses the interface colour, not the profile's palette.
* A custom colour scheme file can take on at most 512 different versions per
  run; after that a changed scheme needs a restart (the notice says so).
* Recordings are plain text: carriage returns and cursor movement outside
  full-screen programs are not interpreted, full-screen programs only get a
  marker line, and passwords typed without echo never appear.
* The session file is written without syncing it to the disk (the settings,
  snippets and layouts are synced): a power cut can lose its last change.
* A crash inside the terminal emulation ends the pane with a notice.
* **Follow system** can delay the start by up to 0.4 s when the desktop portal
  does not answer.
* A window smaller than the minimum size is not enlarged by Patina; the
  desktop decides.
* The pane name row follows the interface size, not the terminal zoom.
* No accessibility tree (see [Accessibility](#accessibility)); drop-down lists
  need the mouse, clicking a text field does not move the focus ring, and the
  path in the crash bar is copied with its button, not selected.
* The profile menu at "+" has no shortcut of its own; the palette has "New tab:
  <profile>".
* A maximised pane is not maximised again after a restart.
* Closing the last pane with `exit` keeps the saved session from before:
  changes of the last few seconds are lost.
* The deny list for profile variables is a guard rail against mistakes, not a
  security boundary: the config file is yours.
* Output in a hidden tab still wakes the interface for a moment (cheap, but
  not free).
* Wayland: Patina only sees minimising through its own button, so the meter
  then keeps its 5 s pace; the compositor may not say where a tab was dropped
  (it then opens in a new window); the dropdown window is a normal window, see
  [One Patina, dropdown window](#one-patina-dropdown-window).
* NVIDIA GPU values (NVML) have not been tried on NVIDIA hardware yet.
* Blur is only offered by KDE Plasma on Wayland, and switching from opaque to
  see-through takes effect after a restart, see [Transparency](#transparency).
* Plugins are installed from a path typed into the settings (on X11 also by
  dropping the file); the answer of a plugin command is dropped when its pane
  closed meanwhile.
