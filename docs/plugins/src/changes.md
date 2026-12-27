# API versions and changes

The plugin API has a version (`api` in the manifest and in every request). Patina only raises
it for changes a plugin could not ignore; additions that old plugins can safely ignore come
without a new version. Patina runs plugins of every API version it knows.

| Patina | API | SDK | What came |
|---|---|---|---|
| 0.8.0 | 1 | 0.1 | plugins: palette commands, status hints, hosts, snippets, `screen.read`, `pane.send`; signatures; `--check-plugin` |
| 0.9.0 | 2 | 0.2 | HTTPS requests through Patina (`network`, `[network]`, `refresh`, `fetched`), an API token (`[secret]`), data channels (`channel.publish`, `channel.read`, `reads`) |
| 0.11.0 | 2 | 0.3 | rules: `rule.events` (`rule_event` call) and `rule.suggest` (`rules` call); the system policy |
| 0.12.0 | 2 | 0.4 | settings fields (`[[setting]]`, `settings` in requests), secret settings fields (`"secret": "<key>"`), plugin repositories, `patina --plugin-tool` |
| 2.0.0 | 2 | 0.5 | `pane.git`: the Git repository of the focused pane (`git` in `command`, `status` and `refresh` requests) |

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
