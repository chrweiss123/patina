# Settings pages: the save rules

For developers. How a page of the settings dialog saves, and the few lines a new page needs.
The code is `src/settings_save.rs` (rules) and `src/settings_ui.rs` (frame).

## Two modes

`Category::mode()` says how a page saves:

| mode | pages | what happens |
|---|---|---|
| `PageMode::Immediate` | all others | a change applies at once and is written as before; the toast "Saved: `what` · Undo" appears (undo writes the old value back); a changed field shows "changed · reset" and "Default: …" |
| `PageMode::Confirm` | the Password manager pages, Relay & sharing, Policy, Rights & log, Providers & models, Rights & autonomous mode, Plugins | changes collect in `State::pending`; the confirm bar shows "N changes `summary`" with Discard / Apply; nothing is written before Apply; fields show "changed (not applied yet)"; the navigation shows a lock |

Leaving a confirm page with changes waiting (close button, Esc, another page, the search, quitting
Patina) opens the dialog "Unsaved changes": Cancel / Discard / Apply. Esc cancels, Enter acts only
on a button that has the focus (Tab).

## What a page does

* **Items of the schema, plain settings**: nothing. `Msg::Set` / `Msg::ResetGroup` end in
  `Outcome::Apply(settings)` or `Outcome::Extra(values)`; on a confirm page the dialog stages them
  (`Pending::stage_settings`, `stage_extra`) and draws the page with the staged settings
  (`State::shown_settings`), so every control shows the pending value.
* **A page with its own `update`**: return `Outcome::Apply(new_settings)` as before. `update` gets the
  staged settings as `current` on a confirm page, so a second change adds to the first.
* **A message that is no setting** (a request to the application, a removal): add one arm to
  `settings_save::stage_label(page, &message)` that returns the `Row` (label, old, new) for the
  bar. The message is kept and replayed on Apply. Without an arm the message runs at once, as an
  action with its own confirmation does (install or remove a plugin, pairing, deleting). Today only
  "Take answer back" on Rights & log is staged this way.
* **A new page**: add the `Category`, its `Section`, `Category::icon`, `description`, and
  `mode()`; `every_page_is_reachable_through_the_navigation` checks the rest.

Staged settings are applied as a patch over the settings of that moment (`settings_save::patch`),
so a change made meanwhile (the panel's place, a reload) is kept.

## Layout

From a window width of 1100 design pixels (`settings_ui::two_columns`) the cards of a page stand in
two columns: build the page with `pages::page_weighted(vec![(weight, card), …])` (weight: about
how many rows); `pages::page` stays one column. Cards come from `pages::section(title, rows)` and
`pages::card(title, action, rows)`; rows from `pages::setting` (control at the right) and
`pages::setting_stacked` (control below the label).
