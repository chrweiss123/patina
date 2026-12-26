# Compatibility

What programs see when they run in Patina, which programs are tested, and
where Patina deliberately differs from other terminals.

## TERM and terminfo

Patina sets `TERM=xterm-256color` and `COLORTERM=truecolor` in every pane, and
`TERM_PROGRAM=patina`. Keep it that way unless you need more: every system
and every remote host knows `xterm-256color`.

The packages also bring a terminfo entry `patina` (deb, rpm, Arch and the
tarball; not the AppImage, whose files other programs do not see). It is
optional. With it, programs know what Patina has beyond xterm: true colour
inside tmux, underline styles, synchronized output, Backspace as DEL on every
system. It leaves out what Patina does not do (clipboard access by programs,
left and right margins, the visual bell).

* **Use it locally:** in a profile of your own (Settings → Profiles, select it →
  Advanced → Environment variables), add `TERM=patina`, and set that profile as
  **Use for new tabs** (the built-in profile cannot be changed).
* **Panes Patina opens for hosts** never get profile variables: they keep
  `xterm-256color`.
* **ssh from a `TERM=patina` shell** to a host without the entry gives
  "unknown terminal type". Use `TERM=xterm-256color ssh host`, or open the
  host from Patina's host list. Patina never copies the entry to other hosts.
* The source is in `/usr/share/doc/patina/patina.terminfo` (and
  `packaging/terminfo/` in the repository). `tic -x patina.terminfo` installs
  it for your user (in `~/.terminfo`).

## Keyboard

Programs get the classic xterm keys. A program that asks for the kitty
keyboard protocol (Neovim, Helix, fish 4 and others do) gets every key with its
modifiers unambiguously, also key releases if it asks for them; it is switched
off in Settings → Terminal → Advanced (`kitty_keyboard` in
[Configuration file](configuration.md)). Patina's shortcuts stay with Patina
either way, and the live-host guard reads the classic keys. Caps Lock and Num
Lock are never reported. A program can push at most 256 keyboard modes per
screen; further pushes are undone.

## Unicode and emoji

* A character takes as many cells as glibc's `wcwidth` says, as for bash,
  readline and vim. Widths are counted per code point: a sequence joined
  with zero-width joiners (a family emoji) takes the cells of its parts.
* Characters the font lacks come from other installed fonts. For emoji and
  CJK install them, see [Font](fonts.md#characters-the-font-lacks).
* A glyph wider than its cells (most colour emoji) is drawn slightly smaller so
  it stays inside them; see [Wide characters and emoji](fonts.md#wide-characters-and-emoji).
* Ligatures are off by default; see [Font](fonts.md#ligatures).

## Tested programs

Checked in CI on Ubuntu 24.04 in a pane of 80 × 24 cells, then 100 × 30, with
a fresh home folder and no user configuration.

| Program | Display | Colours | Mouse | Resizing |
|---|---|---|---|---|
| tmux | status line | green status line | click selects a pane | status line moves |
| screen | second window | red text | n/a (needs configuration) | `stty size` |
| vim | `~` rows, file | syntax colours | click moves the cursor | ruler moves |
| neovim | `~` rows, file | syntax colours | click moves the cursor | ruler moves |
| htop | header | meters | click sorts by a column | header fills the width |
| btop | boxes | graphs | click is taken (best effort) | boxes fill the width |
| less | text | n/a (plain text) | wheel scrolls | more lines |
| mc | panels, key bar | panel colours | click opens a menu | panels fill the window |
| nano | title bar, file | inverse title | click moves the cursor | help lines move |
| fzf | list, counter | prompt and pointer | click selects an item | prompt moves |

## Conformance tests

The CI job `conformance` runs the whole application without a window:

* **vttest** in a Patina pane and in tmux (as the reference), screen by
  screen. Not run: the keyboard menu (it needs a person), VT52 mode (the
  core has none) and vttest's own settings.
* **Answers** to queries: device attributes, status and mode reports, colours,
  sizes, and no answer where Patina deliberately gives none.
* **Character widths** compared with glibc.
* **The programs** above.
* **Keyboard**: a program pushes, pops and sets the kitty keyboard flags and
  reads the keys Patina sends for them (flags 0, 1, 8 and 31, presses,
  repeats and releases).
* **Emoji and CJK** drawn: they come from a fallback font (Noto Color Emoji,
  Noto CJK) and stay inside their two cells.

esctest is not run: it checks the screen by reading it back (DECRQCRA), which
Patina does not allow. The job summary lists every case with its result:
pass, a documented deviation from the list below, n/a or fail.

## Deliberate deviations

Each entry names where the difference comes from: Patina's own choice, the
terminal core (alacritty_terminal), or the reference (tmux).

<a id="osc52"></a>
**osc52** (Patina): programs may neither read nor write the clipboard (OSC 52
is off), so a clipboard query gets no answer.

<a id="decrqcra"></a>
**decrqcra** (Patina): no screen read-back (DECRQCRA): a program could read
what other commands printed.

<a id="xtgettcap"></a>
**xtgettcap** (core): no answer to XTGETTCAP; programs fall back to terminfo.

<a id="xtversion"></a>
**xtversion** (core): no answer to XTVERSION; `TERM_PROGRAM` names Patina.

<a id="decrqss"></a>
**decrqss** (core): no answer to DECRQSS.

<a id="enq"></a>
**enq** (core): no answerback message for ENQ.

<a id="tmux-autowrap"></a>
**tmux-autowrap** (reference): tmux breaks the lines of vttest's autowrap test
(tabs and backspaces at the right margin); Patina shows the letters in order,
as vttest asks.

<a id="origin-mode-cursor-moves"></a>
**origin-mode-cursor-moves** (core): in origin mode (DECOM) the core adds the
top margin of the scrolling region twice to relative cursor moves (CUU, CUD,
CNL, CPL, CHA), so the cursor lands that many lines too low, at most at the
bottom of the region (only a large move up can end above it). Programs rarely
combine the two; vttest's scroll-down test shows it.

<a id="tmux-origin-mode"></a>
**tmux-origin-mode** (reference): tmux does not home the cursor into the
scrolling region in vttest's origin mode test; Patina puts the lines where
vttest says.

<a id="dec-graphics-blank"></a>
**dec-graphics-blank** (reference): in the DEC special graphics `_` is a blank,
as Patina draws it; tmux's text capture shows the letter.

<a id="tmux-reports"></a>
**tmux-reports** (reference): tmux answers vttest's report requests (menu 6)
as itself; Patina's own answers are checked by the answers suite.

<a id="soft-hyphen"></a>
**soft-hyphen** (core): the core gives the soft hyphen (U+00AD) no cell, glibc
gives it one. Text with soft hyphens can end one cell early.

<a id="unicode-version"></a>
**unicode-version** (core): the core knows Unicode 16, glibc 2.39 an older
version: emoji newer than glibc's table take two cells in Patina while glibc
calls them unprintable.

<a id="xtwinops"></a>
**xtwinops** (Patina): programs cannot resize, move, iconify or maximise the
window; the size reports (`CSI 14 t`, `CSI 18 t`) are answered.

<a id="kitty-query-after-set"></a>
**kitty-query-after-set** (core): after a program sets keyboard flags with
`CSI = flags ; mode u` instead of pushing them, the keys follow the new flags,
but the query `CSI ? u` still reports the last pushed ones. Programs push their
flags (Neovim, Helix, fish do), so this rarely shows.

<a id="emoji-monochrome-fallback"></a>
**emoji-monochrome-fallback** (toolkit): the text engine looks for a missing
character in DejaVu Sans before Noto Color Emoji. Where DejaVu Sans is
installed (most distributions), the smileys it has (such as 😀, U+1F600) are
drawn from it in the text colour; other emoji (🎉) come in colour from Noto
Color Emoji. Both stay inside their two cells.

<a id="kitty-stack-limit"></a>
**kitty-stack-limit** (Patina): a program can push at most 256 keyboard modes
per screen; a further push is undone, where the protocol would drop the oldest
mode instead. The terminal core would end the pane at 4097 pushes.
