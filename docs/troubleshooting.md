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

## "unknown terminal type" or odd keys after ssh

You set `TERM=patina` (see [TERM and terminfo](compatibility.md#term-and-terminfo))
and the other host does not know that entry. Start ssh as
`TERM=xterm-256color ssh host`, or remove `TERM=patina` from the profile.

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
