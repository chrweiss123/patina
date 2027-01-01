# Accessibility

What Patina does for people who use the keyboard, need large or high-contrast text, or want
less motion, and what it cannot do. Nothing here is a promise beyond what the tests check; the
last section lists the limits.

## What works

- **Keyboard.** Every dialog, card and menu can be used without the mouse (Tab, Shift+Tab,
  Enter, Space, arrows, Esc; see [Keyboard operation](keyboard-operation.md)), and so can
  the "What's new" window (Left / Right step through the versions) and the theme editor. A
  ring shows the focus after the first key press. Every action of the title bar, the tab bar
  and the pane headers is also a command with a shortcut or an entry in the command palette
  (Ctrl+Shift+P), so nothing is mouse-only; Tab does not walk through the title bar buttons
  themselves.
- **Names for icons.** Every icon-only button has a tooltip with its name. A test scans the
  sources and fails when a new icon-only button has none.
- **Size.** Settings > General > Appearance > Interface size scales the whole interface from 70 to
  200 %: the title bar, tab strip, pane headers, bars, dialogs and cards. The tests build every
  window, overlay and settings page at 70, 100 and 200 % in every colour scheme and check that
  the title bar keeps room for at least one tab down to a 640 px window.
- **Contrast.** Text in the interface reaches WCAG AA (4.5:1) and the focus ring 3:1 on the
  window, pane and card colours of every built-in scheme; a test checks all of them. The *High
  Contrast* scheme reaches 7:1 for the main pairs. For schemes you write yourself the theme
  editor lists every colour pair below AA with its ratio, and Patina adjusts an unreadable
  colour when it draws it (see [Colour schemes](colour-schemes.md#theme-editor-and-accent-colour)).
  An accent colour you choose is adjusted the same way and the adjusted result is shown.
- **Colour is never the only sign.** Notices carry an icon and badges a word beside their
  colour.
- **Less motion.** Settings > General > Animations off, GNOME's "animations off" or
  `PATINA_NO_ANIMATIONS=1` turn every fade, slide and sliding switch into an instant change; the
  pulse of the "Apply" button becomes a steady ring.
- **Language.** The interface is in English and German; terms follow the system language unless
  you set one.

## What does not work

- **No screen reader support.** Patina is built on iced 0.14, which has no accessibility tree
  yet. Screen readers cannot read its windows. The tooltips and labels are what a person gets who
  does not know an icon; they are not spoken.
- **Terminal contents** are not exposed to assistive technology.
- **Tab does not reach the title bar.** The tab strip, the pane headers and the title bar buttons
  take mouse clicks; the keyboard reaches the same actions through shortcuts and the command
  palette (see above), and Ctrl+Shift+N reaches the buttons of notice bars.
- **Drop-down lists** open with the mouse only; with the keyboard, Left / Right change the choice.
- **No system "high contrast" or "large text" switch** is read; use the schemes and the interface
  size above.

## How it is checked

`src/tokens_iced.rs` (`the_chrome_text_is_readable_in_every_built_in_scheme`), `src/ui/tokens.rs`
(every pair of the new look in every scheme), `src/tip.rs` (`every_icon_only_button_has_a_name`),
`src/titlebar.rs` (header geometry at every scale), `src/main.rs` (every overlay in every scheme
and scale) and `src/theme_editor.rs` (the warnings). Reports of anything that does not work for
you are welcome as issues.
