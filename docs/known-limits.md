# Known limits

Deliberate choices and limits of the toolkit or the desktop. Most of them are
also described where the feature is. Security limits (such as the clocks of
paired devices at most an hour apart, and classical TLS to servers without a
post-quantum group) are in
[SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md#known-limits).

* Screen contents are never saved (by design).
* Terminal emulation: no VT52 mode, no screen read-back (DECRQCRA), widths per
  code point, and a few more differences from other terminals; each is listed
  under [Deliberate deviations](compatibility.md#deliberate-deviations).
* **Keyboard protocol**: programs using the kitty keyboard protocol never get
  Caps Lock or Num Lock reported (the toolkit does not tell them), and a
  program can push at most 256 keyboard modes per screen. The protocol is
  switched off in Settings → Terminal → Advanced → Kitty keyboard protocol, see
  [Keyboard](compatibility.md#keyboard).
* **Ligatures**: `->`, `!=` and `||` stay two characters even with ligatures on
  (the text engine shapes them as two words); `=>`, `==`, `<=` and `>=` are
  joined where the font has them, see [Font](fonts.md#ligatures).
* Live hosts: the warning while typing directly into a pane is best effort; the
  broadcast input line is checked reliably, see [Live hosts](live-hosts.md).
* Without shell integration, old output and a bare `$ ` arriving at once can look
  like a prompt, see [user@host in the prompt](user-host.md).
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
* The input editor works only at a prompt Patina recognises (shell integration
  or a `user@host` prompt). It guesses the host of its history from the
  prompt, so after `su` or a further `ssh` commands may land in another host's
  history, see [Input editor](input-editor.md#limits).
* The password detection of the input editor is best effort on the far side of
  ssh (a text match); a token typed as an argument is kept like any command:
  start such a command with a space.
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
* Evidence logs are plain text: carriage returns and cursor movement outside
  full-screen programs are not interpreted, full-screen programs only get a
  note, and passwords typed without echo never appear. They are not
  tamper-evident, and redaction finds typical patterns only (see
  [Evidence log](evidence-log.md)).
* The session file is written without syncing it to the disk (the settings,
  snippets and layouts are synced): a power cut can lose its last change.
* A crash inside the terminal emulation ends the pane with a notice.
* **Follow system** can delay the start by up to 0.4 s when the desktop portal
  does not answer.
* A window smaller than the minimum size is not enlarged by Patina; the
  desktop decides.
* The pane name row follows the interface size, not the terminal zoom.
* No accessibility tree (see [Accessibility](accessibility.md)); drop-down lists
  need the mouse, clicking a text field does not move the focus ring, and the
  path in the crash bar is copied with its button, not selected.
* The profile menu at "+" has no shortcut of its own; the palette has "New tab:
  &lt;profile&gt;".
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
  [One Patina, dropdown window](windows.md#one-patina-dropdown-window).
* NVIDIA GPU values (NVML) have not been tried on NVIDIA hardware yet.
* Blur is only offered by KDE Plasma on Wayland, and switching from opaque to
  see-through takes effect after a restart, see [Transparency](colour-schemes.md#transparency).
* Plugins are installed from a path typed into the settings, from a plugin
  repository, or (on X11) by dropping the file; the answer of a plugin command is dropped when its pane
  closed meanwhile.
* **Panes and windows**: at most 16 windows and 256 panes in all; fewer
  running panes with a low limit of open files (`ulimit -n`): about
  (limit − 256) / 14, so about 54 with the usual 1024. Patina never raises the
  limit (the shells would inherit it). Running panes are the ones with a
  program, the consoles of running tunnels included; disconnected host panes
  hold no files and count only against the 256. A pane, connection or tunnel
  beyond the limit is refused with a notice; a group or layout with more panes
  opens as far as it fits. A restored session brings its host panes back
  disconnected; if other panes of it did not start, `session.json` is first
  copied to `session.json.bak` (see [Session](session.md)).
* **Memory per pane** grows with the scrollback: about lines × columns × 24
  bytes when it is full (10 000 lines of 140 columns ≈ 32 MiB; 100 000 lines of
  200 columns ≈ 460 MiB). Lower `scrollback_lines` when running many panes.
  Two more limits keep hostile output from using more (the terminal core keeps
  both without a bound): the links a program sends (OSC 8) may use 32 MiB per
  pane between two clears of the scrollback (`clear`, `reset`, `CSI 3 J`, `ESC c`;
  a link costs its parameters and address plus 128 bytes), and an address is cut
  after 4096 bytes (parameters and address together). A link that starts past the
  budget is printed as plain text. More than 32 combining marks or zero-width
  characters in a row are dropped; text in any script needs far fewer.
* **Software rendering** is slower than the graphics card; wgpu on a CPU-only
  adapter (llvmpipe) counts as a graphics card, see
  [Troubleshooting](troubleshooting.md#drawing-is-slow-or-the-window-stays-empty).
