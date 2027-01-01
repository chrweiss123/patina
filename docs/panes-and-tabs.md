# Panes and tabs

A window holds tabs, a tab holds one or more panes, and each pane runs its own
shell (or an ssh connection). The keys below are the defaults; all of them can
be changed in the settings (see [Keyboard shortcuts](shortcuts.md)), and every
action is also in the command palette (Ctrl+Shift+P).

## Panes

| What | Keys | Mouse |
|---|---|---|
| Split to the right / below | Ctrl+Shift+E / Ctrl+Shift+O | context menu: Pane, split |
| Focus the neighbouring pane | Alt+Arrow keys | click into the pane |
| Change the sizes | – | drag the divider between two panes |
| Show one pane alone, bring the others back | Ctrl+Shift+X | click the "maximised" pill |
| Move the pane one place (swaps with its neighbour) | Ctrl+Shift+Alt+Arrow keys | drag the name pill |
| Name the pane | Ctrl+Shift+R | context menu: Pane, rename pane |
| Close the pane | Ctrl+Shift+W, or `exit` in the shell | context menu: Pane, close pane |
| Bring back the last closed pane or tab | Ctrl+Shift+Alt+T | – |

- Alt+Arrow keys and Ctrl+PageUp / Ctrl+PageDown move only while there is another
  pane or tab to move to; with a single pane or tab they go to the program
  (tmux, vim and the shell's word movement use them).
- A split pane starts in the folder of the pane it is split from, with the same
  [profile](profiles.md).
- **Show one pane alone** (Ctrl+Shift+X): the other panes keep running (and stay
  in a broadcast) but are hidden. Moving the focus, closing the pane or
  splitting brings the layout back; it is not saved.
- **Moving by mouse**: only named panes show a name pill. Drag it onto the left,
  right, top or bottom quarter of another pane to place it there, or onto the
  middle to swap the two. Esc cancels. Panes move only within their tab.
- **Names**: the name shows as a small pill at the top of the pane and replaces
  the title the shell would set. An empty name brings the automatic title back.
- **Closing**: closing the last pane of a tab closes the tab, the last tab
  closes the window. A protected tab asks first.
- Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the font size (zoom), not the
  layout.

## The context menu

Right click a pane (or Shift+F10, the Menu key) for its menu:

- **At the top**: Copy, Paste and what fits the selection or the click: open or copy the
  link, search for the selection, preview a selected file, decode the selection, ask the AI
  about it.
- **The host**: for the pane's ssh host, or a host name under the pointer or selected, a
  section under its name: open another SSH pane to it, its host note, documentation, SSH
  tunnels and the entries of plugins for the host. A host that only stands in the text is
  never connected to at once: "Connect to host…" fills in the quick connect, Enter connects.
  In a pane where you typed `ssh` yourself, "Open SSH pane" takes over `-p`, `-l`, `-J`
  (jump hosts), `-i` (identity file) and `user@host`; see [Hosts](hosts.md#open-ssh-pane).
  "Host note…" opens the [editor of the host's note](hosts.md#the-note-editor).
- **Groups**: Command block (over a finished command), Pane, Copy as, Search, AI, Tools and
  Plugins open beside the menu (click, point at them, or Right / Enter).
- At the end **Settings** and **Customize menu…**.

Only what fits is shown: a module that is off, the AI without a provider or no plugin entries
leave their entries and groups out. **Customize menu…** lists every entry with a tick: untick
one to hide it (saved at once in `[menu] hidden`, the same list as Settings, Extras, Context
menu). A hidden entry keeps its shortcut and its palette entry.

Keys: Up / Down / Home / End move, Enter or Space chooses, Right or Enter opens a group,
Left or Esc closes it (and leaves the list "Customize menu…"), Esc closes the menu.

The cards never overlap and never leave the window. In a small window the open group moves
the menu aside; where the window is too narrow for both (about 600 px at 100 %), the group
stands in the menu's place (Left or Esc goes back).

## Tabs

| What | Keys | Mouse |
|---|---|---|
| New tab (default profile) | Ctrl+Shift+T | **+** in the tab bar; the arrow next to it lists the profiles |
| Next / previous tab | Ctrl+PageDown / Ctrl+PageUp | click the tab; wheel over the tab bar scrolls it |
| Move the tab left / right | Ctrl+Shift+PageUp / Ctrl+Shift+PageDown | drag the tab |
| Rename the tab | Ctrl+F2 | double click the tab |
| Close the tab | Ctrl+F4 | middle click (not on pinned tabs), or the x button |

Right click a tab for its menu: rename, colour, pin, protect, duplicate, move to
a new or another window, close others, close to the right, close.

- **Colour** marks a tab; **pinned** tabs stay narrow at the left and move only
  among each other; a **protected** tab (lock icon) asks before it closes, also
  when its shell exits or the window closes.
- **Duplicate** copies the layout, folders and profiles; host panes start
  disconnected.
- The dot in front of a tab title shows its state: green for an ordinary tab,
  copper for a host group or a tab that broadcasts, red for a tab with
  [live hosts](live-hosts.md) (red wins). A tab with panes in a broadcast also
  shows how many of them receive in a small copper chip (not when pinned).
- Dragging a tab: Esc cancels. An empty tab name brings the automatic title
  back.
- Name, colour, pinned and protected are saved with the
  [session](session.md).

## Windows

Ctrl+Shift+M opens a new window. To move a tab to another window, use the tab
menu or drag the tab out of the tab bar. `patina --toggle` shows and hides a
dropdown window. All of this is in [Windows](windows.md).

## Keep a layout

The [session](session.md) brings back your windows, tabs and panes at the next
start. To open the same arrangement again and again (for example four panes on
four hosts), save it as a [layout](layouts.md).
