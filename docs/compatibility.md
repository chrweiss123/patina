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

* **Use it locally:** in a profile (Settings → Profiles → Environment variables), add
  `TERM=patina`.
* **Panes Patina opens for hosts** never get profile variables: they keep
  `xterm-256color`.
* **ssh from a `TERM=patina` shell** to a host without the entry gives
  "unknown terminal type". Use `TERM=xterm-256color ssh host`, or open the
  host from Patina's host list. Patina never copies the entry to other hosts.
* The source is in `/usr/share/doc/patina/patina.terminfo` (and
  `packaging/terminfo/` in the repository). `tic -x patina.terminfo` installs
  it for your user (in `~/.terminfo`).

## Unicode and emoji

* A character takes as many cells as glibc's `wcwidth` says, as for bash,
  readline and vim. Widths are counted per code point: a sequence joined
  with zero-width joiners (a family emoji) takes the cells of its parts.
* Characters the font lacks come from other installed fonts. For emoji and
  CJK install them, see [Font](fonts.md).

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

<a id="xtwinops"></a>
**xtwinops** (Patina): programs cannot resize, move, iconify or maximise the
window; the size reports (`CSI 14 t`, `CSI 18 t`) are answered.
