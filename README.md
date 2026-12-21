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

## Installation

Packages are available under [Releases](https://github.com/chrweiss123/patina/releases)
(x86_64). They run on Ubuntu 22.04+, Debian 12+, current Fedora,
AlmaLinux 9+ and Arch.

| System                    | Command                                                    |
|---------------------------|------------------------------------------------------------|
| Ubuntu, Debian            | `sudo apt install ./patina_<version>_amd64.deb`            |
| Fedora, AlmaLinux, RHEL   | `sudo dnf install ./patina-<version>-1.x86_64.rpm`         |
| Arch (AUR)                | `yay -S patina-bin`                                        |
| Anywhere (AppImage)       | `chmod +x Patina-<version>-x86_64.AppImage`, then run it   |

After installation, start Patina from the application menu or with `patina`.
A graphics driver (Vulkan or OpenGL) and Wayland or X11 must be present.

### Verifying signatures

Every file has a signature (`.minisig`). Verify with [minisign](https://jedisct1.github.io/minisign/):

```bash
minisign -Vm <file> -P RWRkA0pqWKUD4hkGAuf8KcUeRlD/dLcItPYUhpc8XAjCQ5dXlivoXBOx
```

## Updates

On startup and every 24 hours after that, Patina asks GitHub whether a newer
version exists and shows a notice. Nothing is downloaded until you click
"Update now". Only packages carrying a valid signature from the key built into
Patina are installed. Running shells stay open; the new version takes effect
after a restart.

| Installation | Update                                                        |
|--------------|---------------------------------------------------------------|
| .deb         | `pkexec apt install` (system password prompt)                 |
| .rpm         | `pkexec dnf install`                                          |
| AppImage     | The file is replaced                                          |
| Arch (AUR)   | Notice only, update with your AUR helper                      |

Disable with `PATINA_NO_UPDATE=1`. This is Patina's only network connection;
there is no telemetry.

## Building

Requires Rust (≥ 1.90) and a C compiler (for `ring`). Graphics and window
libraries are only loaded at runtime.

```bash
sudo apt install rustc cargo gcc
cargo build --release
cargo run --release
```

On slow machines, `cargo build -j 2` limits the load. The shell from `$SHELL`
is started.

## Keyboard shortcuts

| Shortcut                  | Action                                   |
|---------------------------|------------------------------------------|
| Ctrl+Shift+T              | New tab                                  |
| Ctrl+PageUp / PageDown    | Previous / next tab                      |
| Ctrl+Shift+PageUp/Down    | Move tab left / right                    |
| Ctrl+Shift+O              | Split pane below                         |
| Ctrl+Shift+E              | Split pane to the right                  |
| Ctrl+Shift+W              | Close pane (the last one: tab, then window) |
| Alt+arrow keys            | Focus neighboring pane                   |
| Ctrl+Shift+C / V          | Copy selection / paste                   |
| Ctrl+Shift+A              | Select all                               |
| Ctrl+Shift+F              | Search bar (Enter / Shift+Enter: next / previous match, Alt+C: case sensitivity, Esc: close) |
| Ctrl+Plus / Minus / 0     | Larger / smaller / default font size     |

Mouse: dragging selects (double click word, triple click line) and puts the
selection into the primary selection; middle click pastes it. A click focuses
a pane, the dividers can be dragged, the mouse wheel scrolls the history.
Right click opens the context menu (in programs using mouse mode:
Shift+right click). Ctrl+click on an `http`/`https` address opens it in the
browser. Tabs can be dragged in the header bar; middle click closes a tab.
`exit` in the shell closes the pane.

## Security

- OSC 52 (clipboard access by programs) is disabled.
- Window titles from escape sequences are taken as plain text and truncated.
- Pasted text is stripped of escape characters in bracketed paste mode.
- Network only for the update check (HTTPS, GitHub only), signed packages, no telemetry.

## License

GPL-3.0-or-later, see `LICENSE`. Licenses of the crates used: `THIRDPARTY.md`.

## Font

DejaVu Sans Mono is bundled (`assets/fonts`, license: `LICENSE-DejaVu.txt`).

## Not yet included

Configuration file, selectable themes, font selection, saved font size,
mouse reports to programs (except the mouse wheel).
