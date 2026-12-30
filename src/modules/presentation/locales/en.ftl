# SPDX-License-Identifier: GPL-3.0-or-later
module-title = Presentation mode
module-summary = Masks host names, users and secrets on the screen and in copies, for screen sharing. The masking itself is part of Patina. Switching the module off ends presentation mode.
module-short = Masks hosts, users, secrets
module-adds = The command and shortcut that switch presentation mode, the eye button in the header bar with its menu, and the settings of what is masked.
cmd-presentation-toggle = Presentation mode on or off
toggle-help-off = Presentation mode (right click: what is masked)
toggle-help-on = Presentation mode is on: addresses, names and secrets are masked on the screen and in copies. Right click: what is masked
menu-title = Presentation mode
menu-mask = Mask
menu-settings = Presentation mode settings…
toast-on = Presentation mode is on: the screen and copies are masked.
toast-off = Presentation mode is off.
notice-ended = Presentation mode was ended because its module was switched off.
toast-copied = Copied masked: presentation mode is on.
skipped = { $count ->
    [one] 1 own pattern cannot be used and is skipped.
   *[other] { $count } own patterns cannot be used and are skipped.
}
settings-about = Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar.
settings-about-key = Masks addresses, names and secrets on the screen and in copies, for screen sharing. Switch it with the eye button in the header bar or { $key }.
settings-own-patterns = Own patterns are those of the evidence log (above). Programs in the panes still see the real text.
