# FAQ

Short answers; each links to the page with the details.

## Why is `TERM` set to `xterm-256color`?

Every system, and every host you connect to, knows `xterm-256color`, so
programs like vim, less, htop and tmux work everywhere without installing
anything. Patina also sets `COLORTERM=truecolor`, which tells programs that it
shows all colours. Nothing is installed or changed on the hosts you connect
to. The tested programs and the few deliberate differences from other
terminals are in [Compatibility](compatibility.md).

## Should I use `TERM=patina`?

Only if you need what it adds: true colour inside tmux, underline styles
(accepted; drawn as one plain underline), synchronized output. The packages
bring the terminfo entry `patina` (not the AppImage); set `TERM=patina` in the
environment variables of a profile of your own (Settings → Terminal → Profiles → Advanced)
and use it for new tabs. Hosts you reach with ssh from such a shell usually
lack the entry ("unknown terminal type"): there use `TERM=xterm-256color ssh host`, or open the host from
Patina's host list, whose panes always keep `xterm-256color`. See
[TERM and terminfo](compatibility.md#term-and-terminfo).

## Where are my settings, and how do I reset them?

The plain settings are in `~/.config/patina/settings.toml`, shortcuts and profiles in `config.toml`
(see [Configuration file](configuration.md)). The host inventory, snippets, layouts, rules and
tunnels have files of their own next to them. To start over with the defaults, close Patina and move
`settings.toml` and `config.toml` somewhere else; the other files stay as they are. All folders are listed in
[First steps](getting-started.md#where-your-files-are).

## How do I take my setup to another computer?

Settings → **General → Export & Import** writes one `.patina-export` file with the areas
you choose; import it on the other computer, which shows what would change
before anything does. Secrets, histories and the session are never exported.
See [Export and import](export-import.md).

## What are the `.bak` files next to my configuration?

When Patina rewrites a file it could not fully take in (an unknown setting,
comments of your own, a value from a newer version), it first copies the file
to `<file>.bak`, for example `config.toml.bak`, and says so in the notice bar.
`<file>.bak` holds the file as it was before the most recent such rewrite: a
later run replaces it. Before Patina moves a file to a newer file format, it
keeps the old file as `<file>.format-<N>.bak` (`N` is the old format number).
Patina never overwrites or deletes these `.format-<N>.bak` copies (only those
inside a plugin's folder go with the plugin); delete them yourself once you no
longer need them. See [Files and formats](formats.md#backups).

## Can I go back to an older version?

From 3.0 to 2.x: rename the folders back (see [Upgrading to 3.0](upgrading-to-3.md#going-back)),
because 2.x does not read the files of 3.0. Between versions of 3.x: install the older package.
The older Patina reads what it knows from the newer files, tells you once about what it does not
know and keeps a `.bak` before it rewrites a file (plugin files are an exception). To get a file
back exactly as the older version wrote it, copy its `.format-<N>.bak` over it while Patina is
closed. See [Files and formats](formats.md#going-back-to-an-older-version).

## Why can programs not copy to my clipboard (OSC 52)?

OSC 52 lets any program in the terminal read or write your clipboard, also a
program on a remote host you are logged in to. Patina keeps it off for that
reason (see [Security](security.md)). To copy from tmux, vim or an ssh session,
select with the mouse and press Ctrl+Shift+C. When the program uses the mouse
itself (tmux with `mouse on`, vim with `mouse=a`), hold **Shift** while you
select.

## Does Patina run ssh through a shell, or change anything on the server?

No. ssh (and `tsh`) are started directly, never through a shell, with the host
and user names checked first and the host after `--`. The shell integration
only reaches local shells: no variables, files or scripts are sent to ssh
sessions, and nothing is installed on remote hosts. Files there change only
when you upload, rename or delete one ([Drag and drop](drag-and-drop.md),
[File browser](file-browser.md)). See [Hosts](hosts.md) and
[Security](security.md).

## Which network connections does Patina make?

Only those you start or set up: the update check (it can be switched off),
plugins and plugin repositories, AI providers, team libraries, relays and the
direct path of remote access, and your SSH, mosh and telnet connections,
tunnels and VPNs. There is no telemetry. The full list is under
[Security](security.md#network).

## F1 or a shortcut does not reach my program

In full-screen programs (mc, htop, vim) F1 stays with the program;
Ctrl+Shift+? always opens the list of shortcuts. Any other shortcut that a
program needs (for example Shift+F10 in mc) can be moved to other keys or
removed in Settings → General → Keyboard shortcuts. See
[Keyboard shortcuts](shortcuts.md).

## A program gets odd keys (Neovim, Helix, fish)

Programs that ask for the kitty keyboard protocol get every key with its
modifiers in that encoding; programs that do not ask get the classic keys. If a program misreads keys, switch the protocol off in Settings →
Terminal → Advanced → **Kitty keyboard protocol** (`kitty_keyboard = false` in
`[terminal]`). Patina's shortcuts work the same either way. See
[Settings](settings.md).

## Emoji or Chinese characters show as empty boxes

Patina bundles no emoji or CJK font. Install them from your distribution (for
example `fonts-noto-color-emoji` and `fonts-noto-cjk` on Debian and Ubuntu)
and restart Patina. See [Font](fonts.md#characters-the-font-lacks).

## How do I get ligatures (`=>` as an arrow)?

Settings → General → Appearance → **Ligatures** (off by default). JetBrains Mono, the
bundled font, has them; the cursor and selections still work per character.
See [Font](fonts.md#ligatures).

## Where are the log and the crash reports, and what is in them?

In `~/.local/state/patina/`: `patina.log` and `crash-<time>.txt`. They hold no
terminal output, typed text, commands or host names, and nothing is sent
anywhere. See
[Crash reports and log](troubleshooting.md#crash-reports-and-log).

## Does Patina start without a graphics card or driver?

Yes. Without a usable graphics driver Patina draws in software by itself and
says so in the notice bar. Settings → Advanced → System → **Software
rendering** always draws in software (after a restart); for a single start use
`ICED_BACKEND=tiny-skia patina`. See
[Drawing is slow or the window stays empty](troubleshooting.md#drawing-is-slow-or-the-window-stays-empty).

## Patina crashed. Do I get my tabs back?

On the next start a bar offers to restore the tabs, panes, folders and hosts of
the session that did not end cleanly; **Restore** opens them, **Dismiss** drops
the offer. Output and commands are not kept. With "Restore session at startup" on, the
session simply comes back as always. See [After a crash](session.md#after-a-crash).

## Where are plugin tokens kept?

Only in the system keyring (Secret Service, such as GNOME Keyring or KWallet),
never in a file. Without a keyring the plugin runs without its token. See
[Plugins](plugins.md).

## How do I update Patina?

Patina tells you when a new version is out. Packages from the release page are
updated with "Update now"; when you installed from the package repositories or
the AUR, Patina shows the command for your package manager with a copy button.
See [Updates](updates.md).

## How do I report a problem?

Settings, General, "Report a problem", then "Create diagnostic report …". See
[Troubleshooting](troubleshooting.md#report-a-problem).

## Where can I read this handbook offline?

Every package installs these pages to `/usr/share/doc/patina/docs/`; start with
`README.md` there. They are also on GitHub in the folder `docs/`.
