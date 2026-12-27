# github: the pane's Git repository

`github` shows the pull request and the CI status of the branch in the focused pane as a hint in
the header, for example `owner/repo · PR #12 open · CI passed`. It asks
`https://api.github.com` only, works without a token for public repositories and takes a token
for private ones. It needs Patina 2.0.

**Shows:** the right `pane.git`, two requests in one answer, `state` across the `fetched` call,
an optional token with a second round without it, `status_interval` and a palette command that
does the same at once, texts in English and German.
**Rights:** `status`, `palette`, `network` (starts off, and so does the server), `pane.git`
(starts off).

## The manifest

```toml
{{#include ../../../../examples/plugins/github/manifest.toml}}
```

- `pane.git`: the `status` and `command` calls carry `git`, the repository of the focused pane
  (see [Rights](../rights.md#panegit)). Without it the plugin shows nothing.
- `status_interval = 180`: a `status` call every 3 minutes. Each call makes at most 2 requests
  to GitHub, so at most 40 an hour: below the 60 an hour GitHub allows without a token.
- `[network]` names `api.github.com` only; the user approves it.
- `[secret]`: an optional token, sent as `Authorization: Bearer <token>`, only to that server.
- `[[command]]` `github-status`: asks at once, without waiting for the next status call.

## Walk-through

**Which repository.** `target()` reads `request.git`. It goes on only if the remote is on
`github.com`, its path is exactly `owner/repo` (letters, digits and `._-`) and a branch can be
named: the upstream's name on the remote, else the local branch
(`PaneGit::remote_branch()`). Otherwise a status call answers `{}`, and the command answers
with an error ("No GitHub repository in the focused pane"), which reaches the user even without
the right `status`.

**Round 1: two requests with the token.** One answer asks for both, with the headers GitHub
recommends:

```text
GET https://api.github.com/repos/owner/repo/pulls?head=owner:feature%2Fx&state=all&per_page=1
GET https://api.github.com/repos/owner/repo/commits/feature%2Fx/check-runs?per_page=10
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

**One hint.** The `fetched` call builds one hint of at most 80 characters, for 185 seconds (a
little longer than the status interval, so it stays until the next one):

| Part | From | Texts |
|---|---|---|
| repository | the `state` | `owner/repo`, cut with `…` when the hint would be too long |
| pull request | the newest pull request of the branch | `PR #12 open`, `draft`, `merged`, `closed`, `no PR`, `PR unknown` |
| CI | the first 10 check runs of the branch's last commit | `CI failed` (a conclusion `failure`, `timed_out`, `cancelled`, `action_required` or `startup_failure`), else `CI running` (a run not `completed`), else `CI passed`; `no checks`, `CI unknown` |

A problem replaces both parts:

| Response | Hint after the repository |
|---|---|
| 401 | `token refused` |
| 403 or 429 with "rate limit" in the body | `GitHub rate limit reached (add a token)` |
| other 403 | `access denied` |
| 404 | `repository not found (private? add a token)`; `keyring locked` if the token could not be read |
| `refused` | `request refused (approve api.github.com)` |
| `timeout`, `connect`, `tls`, `too-large`, `rate-limited`, … | `GitHub unavailable` |

**Server data is untrusted.** The hint holds only the repository path the plugin checked, the
pull request's number and fixed words. Nothing of a response body reaches the header: no titles,
no messages.

**The tests** build `status`, `command` and `fetched` requests from JSON for every case above,
in both languages, without a server.

## The token

Without a token the plugin works for public repositories, within GitHub's 60 requests an hour
per address (shared with everything else on that address). With a token it also sees private
repositories and gets 5000 requests an hour. Create a fine-grained token with read access to
"Pull requests" and "Checks" of the repositories you want (or a classic token with `repo` for
private repositories) and enter it on the plugin's page. Patina keeps it in the system keyring
and sends it only to `api.github.com`; the plugin never sees it.

## Limits

- Only `github.com`: GitHub Enterprise servers are not known (their host is not
  `api.github.com`).
- The pull request is looked up in the remote's own repository. A pull request from a fork
  into another repository is not found.
- Only the first 10 check runs count. Commit statuses of the older status API are not read.
- The status is refreshed every 3 minutes or when you run **GitHub: PR and CI status**.
- Local panes only: Patina reads no repository on a remote host.
- Privacy: the repository path and the branch go to `api.github.com` with every request.

## The whole source

```rust
{{#include ../../../../examples/plugins/github/src/lib.rs}}
```
