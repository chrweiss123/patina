# UI foundation

For developers. The shared tokens, icons and blocks in `src/ui/`; new screens are built from
these and never write a colour, size or duration themselves.

## Tokens

```rust
let look = ui::tokens();            // active scheme, accent, interface scale, motion setting
let look = ui::resolve(scheme, accent, reduce_motion);   // any combination (tests)
text("Hi").size(look.font.body).color(look.c.text)
```

| group | fields |
|---|---|
| `look.c` colours (all opaque) | `window`, `card`, `raised`, `inset`, `border`, `border_strong`, `divider`, `text`, `muted`, `disabled`, `scrim`, `shadow`, `focus` |
| `look.c.accent` | `base`, `hover`, `pressed`, `on` (text on the fill), `soft` (selected row), `text` (accent as text) |
| `look.c.success/warning/danger/info/purple` | `solid` (dot, bar), `soft` (fill), `text` (on the soft fill, the card and the window) |
| `look.space` | `xxs xs s m l xl xxl` (2 4 6 10 14 20 28 px) |
| `look.radius` | `s m l xl pill` |
| `look.font` | `caption small body heading title mono` |
| `look.motion` | `reduce`, `fast`, `base`, `slow`, `pulse_period`; `pulse(elapsed)` is 0..1 and stays 0 when motion is reduced |

Sizes are multiplied by the interface scale. Colours follow the active colour scheme. The user's
accent (`ui::set_accent`) replaces the scheme's accent; the on-accent, hover, pressed, soft and
text colours are computed from it. `ui::set_reduce_motion` is set from the animations setting
and the system; every duration is then zero and the confirm bar shows a steady border.

Contrast: text is at least 4.5:1 on every surface it appears on, dots, controls and the
focus ring at least 3:1 (WCAG AA). The tokens are pulled towards white or black until they
are; `Look::pairs()` lists every pair and a test checks all built-in schemes with several
accents at three scales. Only `disabled` is exempt.

## Icons

`ui::icon(Name, size, colour)`: one 24-grid line style (1.75 stroke, round), size in design
pixels. Names: `Sliders Palette Terminal Keyboard Server Links Grid Sparkles Shield Share Plug Gear
Search Close Check Lock Unlock Eye EyeOff More Plus Trash Copy Info Warning Error ChevronLeft
ChevronRight ChevronDown ChevronUp Key Clock History Stop Folder Download Refresh Pencil Link
UsbKey` (`Name::ALL`). An icon is a few path strings in `src/ui/icon.rs`; add one there.

## Blocks

| block | use |
|---|---|
| `Card::new(body).title(..).subtitle(..).action(el)` | a section of a page |
| `toggle(on, focused, on_toggle)`, `toggle_labeled`, `toggle_locked(on)` | switch |
| `Segmented::new(options, selected, on_select).focused(b).compact()` | "Off \| For patterns \| For all systems" |
| `Dialog::new(title).mark(Name, Hue).body(el).buttons(vec).footnote(..).modal(on_dismiss)` | dialog frame, shrinks with the window |
| `EmptyState::new(Name, title).hint(..).action(el)` | nothing here yet |
| `Notice::new(Severity, text).title(..).action(el)` | inline info, success, warning, error |
| `toast(text, Some((label, msg)), dismiss)` | "Saved · Undo"; keep it `TOAST_FOR` |
| `page_header(title, description, trailing)` | top of a page |
| `NavItem::new(Name, label, msg).selected(b).locked(b).sub(b).focused(b)` | navigation with a lock on pages that confirm first |
| `Field::new(label, control).help(..).default_text(..).changed(on_reset)` | a setting with "changed · reset" |
| `ConfirmBar::new(n, on_discard, on_apply).summary(..).pulse(phase)` | "N changes … Discard / Apply" |
| `badge(text, Hue)`, `access_chip(Access)`, `status_pill(text, Hue)` | chips (free, confirm, touch, blocked), green-dot pill |
| `button_of(label, Kind)`, `button_icon`, `icon_button(Name, help, Kind, msg)` | buttons; an icon-only button always has its tooltip |

Keyboard focus is the caller's (`focus.rs`): blocks that take focus have a `focused` flag
that draws the ring. iced has no screen-reader support; icon-only controls carry a tooltip
label as their name. `ui::gallery` (tests) builds every block in every scheme, scale and
language; `cargo test foundation_shots -- --ignored` with `PATINA_SCREENS_DIR` set draws it.
