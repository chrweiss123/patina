# API versions and changes

The plugin API has a version (`api` in the manifest and in every request): 1 to 6. Patina
only raises it for changes a plugin could not ignore; additions that old plugins can safely ignore come
without a new version. Patina runs plugins of every API version it knows.

| Patina | API | SDK | What came |
|---|---|---|---|
| 0.8.0 | 1 | 0.1 | plugins: palette commands, status hints, hosts, snippets, `screen.read`, `pane.send`; signatures; `--check-plugin` |
| 0.9.0 | 2 | 0.2 | HTTPS requests through Patina (`network`, `[network]`, `refresh`, `fetched`), an API token (`[secret]`), data channels (`channel.publish`, `channel.read`, `reads`) |
| 0.11.0 | 2 | 0.3 | rules: `rule.events` (`rule_event` call) and `rule.suggest` (`rules` call); the system policy |
| 0.12.0 | 2 | 0.4 | settings fields (`[[setting]]`, `settings` in requests), secret settings fields (`"secret": "<key>"`), plugin repositories, `patina --plugin-tool` |
| 2.0.0 | 3 | 0.6 | timers and the clock, a key-value store, larger network answers with gzip, notices, the header element, desktop notifications (`notify`), host extras, sidebars and forms (`panel`), save and open dialogs; for API 2 too: `pane.git`, the Git repository of the focused pane (`git` in `command`, `status` and `refresh` requests) |
| 2.2.0 | 4 | 0.7 | context menu entries, host cards, pane badges, header bar entries (`status.bar`) and shortcuts; sidebar and form building blocks (tiles, coloured and dimmed buttons, cell styles, unfolding rows, multiple choice, segments, inline fields), settings sections and units, `open_settings`, `copy` (`clipboard`), host targets, publishing from sidebars and commands |
| 2.6.0 | 6 | 0.9 | IOC lookups: the right `ioc.enrich` and the `enrich` call, for the values the user ticks in the IOC card |
| 2.3.1 | 5 | 0.8 | the free layout of sidebars: rows, columns, grids, texts in spans, badges, chips, tiles, buttons, inputs and keyed, virtualised lists (`layout`), updates of only what changed (`update`), the events `remove`, `change`, `toggle` and `click` in list items |

## Patina 2.6.0: API 6

A plugin asks for it with `api = 6`. Plugins of API 1 to 5 run unchanged: an older manifest
that asks for `ioc.enrich` is refused (unknown right), and nothing else changes for it. A
repository entry of an API 6 plugin gets `min_patina` 2.6.0. Moving an API 5 plugin over needs
nothing but `api = 6`.

- **IOC lookups:** the right `ioc.enrich` (low-risk: off). In Patina's IOC card the user ticks
  indicators of compromise and clicks "Look up with …"; only then, and only those values (at
  most 50), go to the plugin in an `enrich` call. The plugin answers with a verdict, a short
  text and a link per value. It may fetch from its approved servers first (`fetched` with
  `"for":"enrich"`). [IOC lookups](extensions.md#api-6-ioc-lookups)
- `ioc.enrich` counts as reading for **powerful** plugins, like `menu.selection`: with
  `network` (which a lookup usually needs) the plugin is marked powerful.
- **SDK 0.9:** `API` = 6; the module `enrich` (`Ioc`, `Verdict`, `Enrichment`),
  `Request::iocs`, `Call::Enrich(&[Ioc])`, `Response::enrich`, `MAX_ENRICH_VALUES`,
  `MAX_ENRICH_TEXT`.

## Patina 2.3.1: API 5

A plugin asks for it with `api = 5`. Plugins of API 1 to 4 run unchanged: everything below
applies only to an `api = 5` manifest (an older one's answers are read as before, the new keys
ignored). A repository entry of an API 5 plugin gets `min_patina` 2.3.1. How to move a plugin
over: [Migration from API 4 to API 5](migration-v5.md).

- **Layout:** a sidebar answer may carry `"layout"` (a tree of nodes) instead of `"panel"`:
  `row`, `column`, `grid`, `scroll`, `section`, `list`, `spacer`, `separator`, `text` (with
  `spans`), `badge`, `chip`, `tile`, `icon`, `button`, `since`, `input`, `select`, `multi`,
  `segment`, and the tables and forms of API 4; sizes (`fill`, shares, `content`, pixels,
  min and max). [Layout](layout.md)
- **Lists:** keyed and virtualised, up to 100,000 items; items unfold in place (`expand`) and
  keep their open state, the scroll position and the focus by key. [Lists](layout.md#lists)
- **Updates:** `"update"` replaces nodes by id and adds, changes, removes and reorders list
  items, all or nothing. [Updates](layout.md#updates)
- **Events:** `click` with `list` and `key` inside a list item, `remove` (the ✕ of a chip),
  `change` (inputs, after a pause in typing) and `toggle`. [Events](layout.md#events)
- **Refreshing a sidebar:** `{"refresh_panel": {"id": "alarms"}}` in any answer that may show a
  notice (a timer's, a fetch's, …) sends the open sidebar a `refresh` event (not started by the
  user; one waits at most, nothing while it is not open), so a timer can keep a sidebar current.
  [Events](panels.md#the-call)
- **Icons** for layouts: `refresh`, `close`, `plus`, `filter`, `chevron-down`,
  `chevron-right`, `link`, `user`, `terminal`, `copy`.
- **SDK 0.8:** `API` = 5; the module `layout` (`Node`, `Span`, `Text`, `Choice`, `List`,
  `Item`, `Width`, `Update`), `Response::layout`, `Response::update`; `PanelEvent::Click`
  has `list` and `key` (a `match` on `Click { id }` needs `..` now), and `PanelEvent::Remove`,
  `Change`, `Toggle`, `Refresh` and `Action::RefreshPanel` are new.

For every API: the answer to the `open` of a sidebar that an `open_panel` showed (or that Patina
reads by itself, such as a pane restored with the session) only shows it; `command`,
`open_host`, `input`, `copy`, `open_settings`, file dialogs and `open_panel` in it are refused.
Before, only a further `open_panel` was. [Sidebars](panels.md#actions)

## Patina 2.2: API 4

A plugin asks for it with `api = 4`. Plugins of API 1 to 3 run unchanged: everything below
applies only to an `api = 4` manifest (an older one's trees and answers are read as before).
A repository entry of an API 4 plugin gets `min_patina` 2.2.0. How to move a plugin over:
[Migration from API 3 to API 4](migration-v4.md).

- **Extensions of Patina's interface**: context menu entries (`[[menu]]`, rights `menu.pane`,
  `menu.selection`, `menu.host`), cards on host names (`hover.host`), badges on panes
  (`pane.badge`), entries in the header bar (`status.bar`) and shortcuts of commands
  (`shortcut`).
  [Menu entries, host cards, badges and shortcuts](extensions.md)
- **Colours** `yellow`, `orange`, `purple`; the header element may have `counters`, each in its
  colour. [Display](display.md#header-element)
- **Sidebars**: tiles, clickable badges, buttons and row actions with `color`, `variant` and
  `disabled`, cells with `style` and `sub`, tables with `expandable` and `detail_columns`.
  [Building blocks](blocks.md#actions)
- **Forms**: `multiselect` (value: an array of option values), `segment` (`options[].color`),
  `inline` on any field; typing in a `live` form reaches the plugin 300 ms after the last key.
  [Forms](forms.md)
- **Settings fields**: `section`/`section_de` (fields in a row with the same section share a
  card), `unit`/`unit_de` on numbers, up to 64 fields. [Settings fields](settings.md)
- **Actions in sidebar answers**: `open_settings`, `copy` (new right `clipboard`), `publish`,
  and `target` (`pane`, `split`, `tab`) and `live` for `open_host`. A `command` answer may
  publish when the plugin lacks `screen.read`.
- **SDK 0.7:** `API` = 4; the module `extend` and its request and answer fields;
  `panel::Tile`, `Look`, `Variant`, `CellStyle`, `HostTarget`,
  `Element::Tiles`, `Element::button_with`, `Badge::id`, `Cell::style`, `Cell::second_line`,
  `Table::expandable`, `RowAction::look`; `Action::OpenSettings`, `Action::Copy`, `target` and
  `live` of `Action::OpenHost`; `display::Counter`, `Header::counter`; `extend::StatusEntry`,
  `Response::status_bar`; `Field::multiselect`, `Field::segment`,
  `Field::inline`, `FormEvent::chosen`.

## Patina 2.0: API 3

A new API version: a plugin asks for it with `api = 3`. Plugins of API 1 and 2 run unchanged;
every field, call and limit below applies only to a plugin whose manifest says `api = 3`. How
to move a plugin over: [Migration from API 2 to API 3](migration-v3.md).

**Patina version.** API 3 needs Patina 2.0 or newer; older versions refuse the manifest. A
repository entry of an API 3 plugin gets `min_patina` 2.0.0 (written by
`patina --plugin-tool index`).

**Manifest.**

- `api = 3`.
- `timer_min_interval`: the shortest interval of the plugin's timers, 1 to 31536000 seconds
  (default 1). [Timers](timers.md)
- `[network]`: `max_response_mib` (1 to 64, default 16), `timeout` (1 to 300 seconds, default
  60), `connect_timeout` (1 to 300, default 10). [Network in API 3](network-v3.md)
- `[[panel]]` (at most 8): `id`, `title`, `title_de`; comes with the right `panel`.
  [Sidebars](panels.md)

**Rights.**

- `notify`: desktop notifications. [Display](display.md#desktop-notifications)
- `panel`: sidebars of its own. [Sidebars](panels.md)
- `status` now also covers the header element of the plugin.
- Both new rights are low-risk; like every right the manifest asks for, they are ticked in the
  install review. A system policy can deny them (`deny_rights`).

**Calls.**

- `start`: once after the plugin is loaded (Patina's start, install, update, switched on).
- `timer`: a tick of one of its timers; the request has `timer` (the name).
- `panel`: opening a sidebar and everything the user does in it; the request has `panel` (the
  sidebar's id) and `event` (`open`, `click`, `select`, `row_action`, `filter`, `form_change`,
  `form_submit`, `form_cancel`).
- `file`: the outcome of a save or open dialog; the request has `file` (`op`, `result`,
  `name`, `text` or `base64`, `state`).
- `fetched` may now follow `timer`, `start` and `panel` calls too (`for`).

**Request fields.**

- `now_ms` (every request): the time, UTC, in milliseconds since 1970.
- `tz` (every request): `name` (IANA, when known) and `offset_secs`.
- `timer`, `panel`, `event`, `file`: see the calls above.

**Answer fields.**

- `timers`: `[{"name", "every_secs"}]` starts, changes (`every_secs`) or stops (`0`) timers; in
  the answer to every call except `hosts`, and not in an answer with `fetch`.
- Actions `notice` (`text`, `level`, `secs`, `action`), `header` (`text`, `icon`, `level`,
  `tip`, `click`, `secs`; `null` removes it), `notify` (`title`, `body`).
- `file`: `{"save": {"name", "text" | "base64"}}` or `{"open": {"extensions", "max_bytes",
  "binary"}}`, with an optional `state`.
- `hosts` entries: `subtitle`, `severity` (`none`, `info`, `warning`, `critical`), `badge`.
  [Host extras](host-extras.md)
- The answer to a `panel` call: `panel` (the tree of elements, with `form` elements) and
  `actions` (`open_host`, `input`, `command`, `open_panel`, and `notice`, `header`, `notify` as
  elsewhere), `timers` as in other answers. [Sidebars](panels.md),
  [Forms](forms.md)
- Requests (`fetch`): `timeout` and `connect_timeout` per request, 1 to 300 seconds.
- An `error` answer to a command shows as a notice with the level `error` (still not a
  failure).

**Host functions.** The module may import five functions of its key-value store from module
`patina` (`store_get`, `store_set`, `store_delete`, `store_keys`, `store_clear`); they are the
only imports allowed, and only with `api = 3`. [Storage](storage.md)

**Limits:** larger answers, responses, timeouts and request rates, and limits for timers, the
store, notices, sidebars, forms and files; all on [Limits](limits.md).

**Also new in Patina 2.0, for every API:**

- **Trusted sources.** Users can mark a repository or a signing key as trusted; plugins from it
  install and update without the rights review. [Your own repository](repository.md#a-repository-users-trust)
- **The review ticks every right the manifest asks for** (except what the system policy denies);
  an update signed with the same key ticks its new rights.
- Plugin files up to 32 MiB and modules up to 16 MiB (before: 8 and 4 MiB); up to 128
  installed plugins (before: 32).

**SDK 0.6:** `API` = 3; `Request::now_ms`, `tz`, `timer`, `panel_event()`, `form_event()`;
`Call::Start`, `Call::Timer`, `Call::Panel`, `Call::File`; `Response::timer`, `notice`, `header`,
`panel`, `save_text`, `save_bytes`, `open_file`; the modules `store`, `display`, `panel`, `form`
and `file`; `Fetch::timeout`, `connect_timeout`; `Host::subtitle`, `severity`.

## Patina 2.0: within API 2

- **The right `pane.git`**: `command`, `status` and `refresh` requests carry
  `git` with the branch, the upstream and the remote's host and path of the focused local pane.
  Patina 1.0 and older refuse a manifest with this right, so a repository entry of such a
  plugin needs Patina 2.0 (`min_patina` 2.0.0). See [Rights](rights.md#panegit).
- **SDK 0.5:** `Request::git`, `PaneGit` (with `remote_branch()`), `GitRemote`.
- **A new example:** [github](examples/github.md), the pull request and CI status of the
  pane's branch.

Plugins of 1.0 run unchanged.

## Patina 0.12

New, all within API 2:

- **Settings fields.** `[[setting]]` in the manifest (text, number, switch, choice, list,
  secret); every request carries `settings`. Patina 0.11 and older refuse a manifest with
  `[[setting]]`, so set it only if your plugin needs 0.12. See [Settings fields](settings.md).
- **Secret fields.** Up to 3 more tokens; a request names one with `"secret": "<key>"`. See
  [Secrets](secrets.md).
- **Repositories.** Signed plugin lists on a web server, with `min_patina` per entry. See [Your
  own repository](repository.md).
- **`patina --plugin-tool`** packs, signs, lists and verifies. `pack.sh` keeps working.
- **SDK 0.4:** `Request::settings`, `setting_text()`, `setting_number()`, `setting_switch()`,
  `setting_list()`, `Fetch::secret_named()`, `FetchSecret`.

Plugins of 0.11 run unchanged.

## Staying compatible

- Ignore request members and calls you do not know (the SDK does).
- Check `api` in the request if you care; the SDK answers requests of a newer API with an error
  ("this plugin needs another version of Patina").
- Use new manifest features only when you need them: each one raises the Patina version your
  plugin needs.
