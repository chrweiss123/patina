# API versions and changes

The plugin API has a version (`api` in the manifest and in every request): 1, 2 or 3. Patina
only raises it for changes a plugin could not ignore; additions that old plugins can safely ignore come
without a new version. Patina runs plugins of every API version it knows.

| Patina | API | SDK | What came |
|---|---|---|---|
| 0.8.0 | 1 | 0.1 | plugins: palette commands, status hints, hosts, snippets, `screen.read`, `pane.send`; signatures; `--check-plugin` |
| 0.9.0 | 2 | 0.2 | HTTPS requests through Patina (`network`, `[network]`, `refresh`, `fetched`), an API token (`[secret]`), data channels (`channel.publish`, `channel.read`, `reads`) |
| 0.11.0 | 2 | 0.3 | rules: `rule.events` (`rule_event` call) and `rule.suggest` (`rules` call); the system policy |
| 0.12.0 | 2 | 0.4 | settings fields (`[[setting]]`, `settings` in requests), secret settings fields (`"secret": "<key>"`), plugin repositories, `patina --plugin-tool` |
| 2.0.0 | 2 | 0.5 | `pane.git`: the Git repository of the focused pane (`git` in `command`, `status` and `refresh` requests) |
| 2.0.0-alpha.4 | 3 | 0.6 | timers and the clock, a key-value store, larger network answers with gzip, notices, the header element, desktop notifications (`notify`), host extras, sidebars and forms (`panel`), save and open dialogs |

## API 3 (Patina 2.0.0-alpha.4)

A new API version: a plugin asks for it with `api = 3`. Plugins of API 1 and 2 run unchanged;
every field, call and limit below applies only to a plugin whose manifest says `api = 3`. How
to move a plugin over: [Migration from API 2 to API 3](migration-v3.md).

**Patina version.** API 3 needs Patina 2.0.0-alpha.4 or newer; older versions refuse the
manifest. A repository entry of an API 3 plugin gets `min_patina` 2.0.0 (written by
`patina --plugin-tool index`); `min_patina` counts a pre-release as its release, so the
pre-releases of 2.0.0 before alpha.4 offer such a plugin and then refuse its manifest.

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

**Limits** (all on [Limits](limits.md)):

- answer 16 MiB (API 1/2: 256 KiB), actions per answer 64 (4);
- response body 16 MiB, up to 64 MiB, gzip unpacked by Patina (64 KiB, no gzip); connect /
  request / whole call 10 s / 60 s / 10 minutes (5 / 15 / 30 s); 120 requests a minute (10);
- a request larger than 256 KiB gets memory (up to 1 GiB), fuel and time in proportion;
- timers: 32 per plugin, 1 second to a year;
- store: 16 MiB per plugin, keys up to 1024 bytes;
- notices and desktop notifications: 10 a minute each; the header element changes twice a
  second at most;
- sidebars: 100,000 rows, 10,000 other elements, 8 panel actions per answer; forms: 500
  fields, 5,000 entries per list;
- files: 64 MiB to save or open.

**Also new in Patina 2.0.0-alpha.4, for every API:**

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

## Patina 2.0

New, within API 2:

- **The right `pane.git`** (off at install): `command`, `status` and `refresh` requests carry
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
