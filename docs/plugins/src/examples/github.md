# github: the pane's Git repository

`github` shows the pull request and the CI status of the branch in the focused pane in its own
element of the header, for example `PR #12 open · CI passed` with a green check. It asks
`https://api.github.com` only, works without a token for public repositories and takes a token
for private ones. It is an API 3 plugin and needs Patina 2.0.0-alpha.4.

**Shows:** the right `pane.git`, two requests in one answer, `state` across the `fetched` call,
an optional token with a second round without it, `status_interval` and a palette command that
does the same at once, a header element with colour, icon, tooltip and click, a notice instead
of an error answer, larger answers of API 3, texts in English and German.
**Rights:** `status`, `palette`, `network` (starts off, and so does the server), `pane.git`
(starts off).

## The manifest

```toml
{{#include ../../../../examples/plugins/github/manifest.toml}}
```

- `api = 3`: the header element, notices, answers of up to 16 MiB (gzip-compressed on the way,
  unpacked by Patina; see [Network in API 3](../network-v3.md)). No `max_response_mib`: a page of
  100 check runs is about half a megabyte.
- `pane.git`: the `status` and `command` calls carry `git`, the repository of the focused pane
  (see [Rights](../rights.md#panegit)). Without it the plugin shows nothing.
- `status_interval = 180`: a `status` call every 3 minutes. Each call makes at most 2 requests
  to GitHub, so at most 40 an hour: below the 60 an hour GitHub allows without a token. The
  plugin keeps `status_interval` instead of a [timer](../timers.md): timer calls do not carry
  `git`, so a timer would not know the repository.
- `status`: the plugin's element in the header. `palette`: the command, and a click on the
  element that runs it.
- `[network]` names `api.github.com` only; the user approves it.
- `[secret]`: an optional token, sent as `Authorization: Bearer <token>`, only to that server.
- `[[command]]` `github-status`: asks at once, without waiting for the next status call.

## Walk-through

**Which repository.** `target()` reads `request.git`. It goes on only if the remote is on
`github.com`, its path is exactly `owner/repo` (letters, digits and `._-`) and a branch can be
named: the upstream's name on the remote, else the local branch
(`PaneGit::remote_branch()`). Otherwise a status call takes the header element away
(`{"actions":[{"header":null}]}`), and the command answers with a notice ("No GitHub repository
in the focused pane"), which needs no right.

**Round 1: two requests with the token.** One answer asks for both, with the headers GitHub
recommends:

```text
GET https://api.github.com/repos/owner/repo/pulls?head=owner:feature%2Fx&state=all&per_page=1
GET https://api.github.com/repos/owner/repo/commits/feature%2Fx/check-runs?per_page=100
```

The branch is percent-encoded (every byte outside `A-Za-z0-9._~-`), so `feature/x` becomes
`feature%2Fx` and a branch name cannot change the URL. The `fetched` call carries no `git`, so
the answer keeps the repository and the branch in its `state`:
`{"repo":"owner/repo","branch":"feature/x"}`.

**Round 2: without the token.** If a response comes back with `secret-missing` (no token
saved), `secret-locked` (the keyring is locked; background requests never ask to unlock it) or
`secret-unavailable` (no keyring), the plugin asks for the same requests once more without
`.secret()`. Patina allows two rounds per call. The `state` of round 2 records why
(`"retry":"secret-missing"`), so round 2 never asks again, whatever comes back.

**The header element.** The `fetched` call sets the plugin's element in the header. It stays
until the next status call changes it; a click runs the command again:

| Part | From | Texts |
|---|---|---|
| pull request | the newest pull request of the branch | `PR #12 open`, `draft`, `merged`, `closed`, `no PR`, `PR unknown` |
| CI | the first 100 check runs of the branch's last commit | `CI failed` (a conclusion `failure`, `timed_out`, `cancelled`, `action_required` or `startup_failure`), else `CI running` (a run not `completed`), else `CI passed`; `no checks`, `CI unknown` |
| colour and icon | the CI state | passed: `ok` and `check`; failed: `error` and `alert`; running: `info` and `hourglass`; no checks or unknown: `neutral` and `eye`; a problem: `warning` and `alert` |
| tooltip | the `state` and the pull request | `owner/repo · feature/x · #12: <title>` |

```json
{"actions":[{"header":{"text":"PR #12 open · CI passed","icon":"check","level":"ok",
  "tip":"owner/repo · feature/x · #12: Fix the parser","click":{"command":"github-status"}}}]}
```

The command's answer also holds a notice, `owner/repo · PR #12 open · CI passed` (at most 80
characters, a long repository path cut with `…`), so the user sees at once that it ran: level
`info`, or `warning` for a failed CI or a problem.

A problem replaces both parts of the text:

| Response | Text |
|---|---|
| 401 | `token refused` |
| 403 or 429 with "rate limit" in the body | `GitHub rate limit reached (add a token)` |
| other 403 | `access denied` |
| 404 | `repository not found (private? add a token)`; `keyring locked` if the token could not be read |
| `refused` | `request refused (approve api.github.com)` |
| `timeout`, `connect`, `tls`, `too-large`, `rate-limited`, … | `GitHub unavailable` |

**Server data is untrusted.** The element's text holds only the pull request's number and
fixed words. Only its tooltip holds the repository path the plugin checked, the branch and the
pull request's title (cut to 120 characters); Patina makes every plugin text one line without
hidden characters, cuts it and names the plugin above the tooltip. No message of a response body
is shown anywhere.

**The tests** build `status`, `command` and `fetched` requests from JSON for every case above,
in both languages, without a server.

## The token

Without a token the plugin works for public repositories, within GitHub's 60 requests an hour
per address (shared with everything else on that address). With a token it also sees private
repositories and gets 5000 requests an hour. Create a read-only token for the repositories you
want (it needs to read their pull requests and checks; a classic token needs `repo` for private
repositories) and enter it on the plugin's page. Patina keeps it in the system keyring
and sends it only to `api.github.com`; the plugin never sees it.

## Limits

- Only `github.com`: GitHub Enterprise servers are not known (their host is not
  `api.github.com`).
- The pull request is looked up in the remote's own repository. A pull request from a fork
  into another repository is not found.
- Only the first 100 check runs count. Commit statuses of the older status API are not read.
- The status is refreshed every 3 minutes or when you run **GitHub: PR and CI status**.
- Local panes only: Patina reads no repository on a remote host.
- Privacy: the repository path and the branch go to `api.github.com` with every request.

## The whole source

```rust
{{#include ../../../../examples/plugins/github/src/lib.rs}}
```
