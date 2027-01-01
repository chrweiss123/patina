# Colour schemes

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
other five reaches a contrast of at least 4.5:1 (WCAG); the ANSI colour that
stands for the background (black on dark, white on light schemes) needs 3:1.

Choose a scheme under **Settings, General, Appearance** (cards with a preview; the arrow
keys move through them), in the **command palette** ("Color scheme: ...") or in
the config file (`scheme = "graphite"`). A profile can use any scheme for its
terminal area (see [Profiles](profiles.md)).

## Follow system

"Follow system" reads the desktop's `color-scheme` from the XDG desktop portal
(`org.freedesktop.appearance`: dark, light or no preference) through `gdbus` (a local
process with a fixed argument list, no shell) and listens to its change signal, so a switch
on the desktop shows at once. Without a portal Patina asks `gsettings` for `color-scheme`
(`prefer-dark`, `prefer-light`), then looks at `$GTK_THEME`, and asks again every 30 seconds.
"No preference" and `default` (what GNOME reports for its light style) are decided by the
`gtk-theme` setting: a name containing "dark" means dark, any other light. Without any hint
Patina uses dark. With a fixed scheme nothing is checked.

## Your own schemes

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
version = 1                 # optional: the file format (see "Files and formats")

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
success = "#7ee08f"         # new in 3.1: the green of "done" notices and badges
warning = "#f0c674"         # new in 3.1: the amber of warnings
danger = "#ff9a8f"          # warning and live text; also the red of errors in the 3.1 look
danger_soft = "#ff7b6e29"
danger_soft_strong = "#ff7b6e3d"
info = "#7fd0e8"            # also the blue of information notices in the 3.1 look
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

## Theme editor and accent colour

You do not have to write the file by hand. **Settings → General → Theme editor**
lists your own schemes and opens an editor for one: window, card, text, border,
accent and the four status colours (success, warning, danger, info), each with
the base value to start from and a reset. While you edit, the whole interface
(not the terminal area) shows the draft, a preview gallery shows cards, buttons,
notices and badges, and every colour pair that falls below WCAG AA (4.5:1 for
text, 3:1 for the accent) is listed with its ratio. Patina still keeps text
readable: it adjusts such colours when it draws them, and the list says what is
shown instead. **Save and use** writes the file (mode 600) into the themes
folder and switches to it. Duplicate, delete (after a confirmation), import and
export work on these files. Import is strict: the file must have no problem at
all (the rules above), it is limited to 32 KB and it never runs anything;
export never overwrites an existing file. Paths are typed as full paths.

**Settings → General → Appearance → Accent color** replaces the accent of every scheme
(`accent = "#RRGGBB"` in `[appearance]`, or empty for the scheme's own accent).
Patina adjusts an accent that would be unreadable on the card colour and shows
the adjusted result next to your choice.

## Transparency

**Settings, General, Appearance, Background opacity** makes the terminal area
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
