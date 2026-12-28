# Keyboard operation

Every dialog and overlay can be used without the mouse. While one is open the
keys stay in it and never reach the shell; closing it puts the focus back on the
terminal.

- **Tab / Shift+Tab** move through all controls of the dialog (and wrap around);
  a coloured ring shows where the focus is. It appears with the first key press
  and scales with the interface size.
- **Enter or Space** presses a button or flips a switch.
- **Arrow keys** change the choice in a segmented control or the colour scheme
  cards, step a number field (Left/Down: less, Right/Up: more; also the font
  list), move between the sections of the settings sidebar, the tabs of a section
  and the rows of the shortcut list. Typing in a text field works as usual.
- **Esc** closes the dialog. With a text field being edited or a shortcut being
  captured, the first Esc only ends that. In the shortcut list, Enter or Space on
  a row starts capturing; while capturing, Tab and the arrow keys do not move
  the focus (with Ctrl or Alt they can be the new shortcut), Backspace or Delete removes the shortcut and Esc cancels. The host dialog is the exception: Esc
  cancels it directly.
- **Settings search**: Ctrl+F in the settings dialog puts the focus on the
  search field at the top of the sidebar (Shift+Tab from the section list
  reaches it too). Enter
  opens the first hit; Esc empties the field, a second Esc leaves it (see
  [Searching the settings](settings.md#searching-the-settings)).
- **Advanced blocks** at the end of a settings page open and close with Enter or
  Space on their header; a closed block has no stops for Tab.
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
  the pane (see [Keyboard shortcuts](shortcuts.md)). Tabs: Ctrl+PageUp / PageDown and
  Ctrl+Shift+PageUp / PageDown; there is no Ctrl+Tab, because programs in the
  terminal need it.

Clicking into a text field does not move the focus ring; Tab continues from
where the ring was. Drop-down lists (the font, the colour scheme of a profile)
open with the mouse only; with the keyboard, Left / Right change the choice
without opening the list.

## Accessibility

Patina is built on iced 0.14, which has no accessibility tree yet. Screen
readers therefore cannot read its windows, and the icon-only buttons (tab
close, settings, search, ...) carry no spoken labels. What is there instead:
everything can be reached with the keyboard (see above), every action is in the
command palette with its full name, colours meet a contrast of at least 4.5:1
for text and 3:1 for the focus ring, and the interface scales (Settings,
Appearance). Terminal contents are not exposed to assistive technology.
