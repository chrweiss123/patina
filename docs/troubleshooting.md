# Troubleshooting

The log is `patina.log` in the state folder (see [Crash reports and log](#crash-reports-and-log));
`PATINA_LOG=debug patina` writes more detail into it.

`PATINA_DEBUG_KEYS=1 patina` prints every keyboard event and the shortcut it
maps to on stderr. Only use it for diagnosis: typed text appears in the output.

`PATINA_NO_ANIMATIONS=1 patina` switches the subtle fades (overlays, tabs) off,
whatever the setting says. They are also off when the system turns animations
off (`gsettings get org.gnome.desktop.interface enable-animations` is `false`;
asked at startup and at most once a minute when an animation would start).
Nothing ticks while no animation runs.

A notice "… is from a newer Patina" or a `.format-<n>.bak` file next to one of
your files: see [Files and formats](formats.md) (what changed, and how to go
back to an older version).

## A feature does not work: the tool check

mosh or telnet hosts are not offered, links do not open, there are no desktop
notifications? **Settings → Advanced → System → Tool check** (or "Tool check" in
the [command palette](command-palette.md)) lists the programs on this computer
that Patina's features start, whether each is found, what needs it and, when it
is missing, the install command for your distribution (apt, dnf or pacman, read
from `/etc/os-release`) with a "Copy" button. Patina never runs that command. Other
distributions get a plain hint to use their package manager, without a command.

| Program | Needed for |
|---|---|
| `ssh` (required) | ssh hosts, the file browser (SFTP over ssh), tmux on hosts, shared connections, tunnels, the host cockpit |
| `tsh` | Teleport hosts (from Teleport, not from the distribution) |
| `mosh`, `telnet` | mosh and telnet hosts |
| `git` | Git info in the pane header, the team library |
| `xdg-open` | opening links |
| `notify-send` | desktop notifications |
| `gdbus`, `gsettings` | following the desktop colour scheme and animation setting |
| `less` | opening the scrollback in a pane when no editor is set |

Coding agents (`claude`, `codex`, `aider`, `gemini`, `opencode`) are listed as
information only. The check only looks for an executable file in `PATH`: it
starts nothing, asks no program for its version, installs nothing and uses no
network. The page checks again each time it is opened, and with "Check again".
Programs on hosts (tmux, `mosh-server`) are not checked; a [VPN](vpn.md) and a
[serial console](serial-console.md) need no program. Paths in your home folder
are shown with `~`. Git info looks for `git` once per start: after installing
it, start Patina again.

## "unknown terminal type" or odd keys after ssh

You set `TERM=patina` (see [TERM and terminfo](compatibility.md#term-and-terminfo))
and the other host does not know that entry. Start ssh as
`TERM=xterm-256color ssh host`, or remove `TERM=patina` from the profile.

## A program misreads keys, or ignores Caps Lock and Num Lock

Programs that ask for the kitty keyboard protocol (Neovim, Helix, fish 4 and
others) get every key in that encoding. If one misreads keys, switch the
protocol off in **Settings → Terminal → Advanced → Kitty keyboard protocol**
(`kitty_keyboard = false` under `[terminal]`): every program gets the classic
keys at once. Caps Lock and Num Lock are never reported to such programs (the
toolkit does not tell them), so a program cannot learn their state from
Patina. `PATINA_DEBUG_KEYS=1` (above) shows what the keyboard sends. See
[Keyboard](compatibility.md#keyboard).

## Ligatures: `->` or `!=` stay two characters

That is expected. With ligatures on (Settings → General → Appearance → Ligatures), pairs
like `=>`, `==`, `<=` and `>=` are joined where the font has them (JetBrains
Mono does, DejaVu Sans Mono does not); pairs with a place where a line may
break, such as `->`, `!=` and `||`, stay two characters. See
[Font](fonts.md#ligatures).

## Drawing is slow or the window stays empty

Patina draws with the graphics card (wgpu) when it finds a usable one and falls
back to software (tiny-skia) by itself when it does not; a notice then says
"No usable graphics driver was found". Software rendering is slower but needs
no graphics driver.

- **Settings → Advanced → System → Software rendering**
  (`[appearance] software_rendering = true`) always draws in software. It takes
  effect after a restart; the settings page shows what draws now.
- For a single start: `ICED_BACKEND=tiny-skia patina`. Patina leaves a value
  you set alone and gives the programs in its panes your value back.
- A machine whose only "graphics card" is the CPU (Mesa llvmpipe or lavapipe)
  counts as one; software rendering may be faster there.
- If Patina did not draw its first picture last time (a driver that hung or
  crashed), the next start draws in software once and says so: "Patina did not
  draw its first picture last time". If that keeps happening, turn on software
  rendering.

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
  paths show the home directory as `~`. The level is set in Settings → Advanced → System
  (`[general] log_level`, applied at once) and by the environment variable
  `PATINA_LOG` (`error`, `warn`, `info`, `debug` or `trace`), which wins over the
  setting. The default is `info`.

## Report a problem

Settings, General, "Report a problem": "Create diagnostic report …" collects
the Patina version and package type, the system (distribution and kernel), the
desktop with Wayland or X11, the output of `patina --check-config` and the last
200 lines of `patina.log`. Before you see it, the report is cleaned: your home
folder becomes `~` (folders below it, except the hidden ones of Patina and the
desktop, and paths on `/mnt`, `/media` and the like are hidden as `[path]`; below
`/opt`, `/var/www`, `/var/lib` and `/tmp` the first folder is hidden, except
Patina's and the system's), host names of two labels such as `acme.com` (not
`example.com`/`.org`/`.net`, `github.com` and file names like `main.rs`), your
user and host name (also inside longer words), the host and user names of your
saved lists and of `~/.ssh/config`, IP and MAC addresses, machine and serial
numbers, e-mail addresses, known secrets, keys and tokens in links and the values
of your vault are masked. Read the preview before you send it: a name Patina
does not know and that is not a pattern of the report (your own patterns are
masked too, Settings, Terminal, Evidence log) can still stand in it.

The preview shows the whole text; untick what should not go along (system,
config check, log). Then "Copy", "Save as file" (`~/patina-report-<time>.txt`,
mode 600, never overwrites) or "Open issue on GitHub": the browser opens a new
issue on `chrweiss123/patina` with the report filled in. A report too long for
a link fills in a short text instead and asks you to attach the saved file.
Nothing is sent by Patina itself. "Open log folder" opens the state folder in
the file manager.
