# Team library

A team library is a git repository with snippets, runbooks, host lists, rules,
[host info](host-info.md) and plugin data that a team shares. Patina fetches it and publishes to it only when you
click, shows every change before it applies it, and never overwrites one of your
own items without asking.

Teams with a [relay](relay-management.md) can also share snippets and runbooks in
end-to-end encrypted folders on the relay, without git: see
[Sharing over a relay](relay-sharing.md).

## What it needs

- `git` on the computer. Patina runs it directly (never through a shell) with your
  own credentials and stores no password:
  - **ssh** (`git@host:team/library.git`, `ssh://…`): your key must be in the
    ssh agent (or have no passphrase) and the server's host key must be known
    (connect once with `ssh` or `git` in a terminal). Patina runs ssh in batch
    mode: it never asks for a passphrase or a host key on a hidden terminal. A
    `core.sshCommand` in your global or system git config (for example
    `ssh -i ~/.ssh/team`) is used, with `-o BatchMode=yes` added. A `GIT_SSH` or
    `GIT_SSH_COMMAND` you set yourself is used as it is.
  - **https**: your git credential helper (`git config credential.helper`)
    answers. A URL with a user name or password (or a token in their place)
    in it is refused.
  - **A shared folder**: an absolute path or `file:///…` to a bare repository.
- Your git name and e-mail address (`git config --global user.name` / `user.email`)
  for publishing: commits carry them.

## Setting up a library

Settings → **Snippets & automation → Team library**, "Add a library": a name, the git URL and the branch
(default `main`). Patina keeps a private clone in
`$XDG_DATA_HOME/patina/library/<id>/` (named after the library, folder mode 700)
and fetches once. An empty
repository is fine: the first publish fills it. Up to 8 libraries.

"Fetch when Patina starts" (off by default) fetches the library when Patina starts;
what it brings still waits for you to apply it.

"Remove" forgets the library and its clone. The items you took from it stay as your
own.

## Fetching

"Fetch" fetches the branch and lists what would change here, per item: added,
changed, removed. Nothing changes until you click **Apply**.

A **conflict** is an item that you changed here and that also changed in the
library (or that one side removed while the other changed it), or a new library item
with the name of one of your own items. For each conflict choose:

- **Keep mine**: your version stays; it goes out with your next publish.
- **Take theirs**: the library's version replaces yours.
- **Keep both**: the library's version takes the item's place, yours stays as an
  own copy ("… copy").

"Apply" is only possible once every conflict has a choice. "Discard" changes nothing.

Patina stays usable while it fetches, compares and applies; the library's buttons wait
until it is done. A snippet, rule or host list you change here while an apply runs keeps
your change: the library's version comes again with the next fetch.

## Publishing

First add your own items: "Items" on a library, then "Add to this library". They go
out with the next publish.

"Publish" fetches first. When the library has changes you do not have yet, they are
listed and you apply them first. Then Patina lists what it would send (added, changed,
removed); untick what should stay here only. "Publish" makes one commit with your git
name and pushes it. Patina never pushes with force: when someone else was faster, it
fetches and shows what came in.

## Items from a library

Items from a library are marked "Library: *name*" in the lists of snippets, rules,
host lists and runbooks. You can edit them; your edits go out with your next publish.
"Make a local copy" (under "Items") adds your own copy that no library touches.

**Rules** from a library always arrive switched off and never run without asking.
Switch them on here if you want them; that switch is yours: a library update never
turns a rule on or off and never makes it automatic, and switching it is no change
that a publish sends.

## The repository layout

```text
patina-library.toml           format = 1, name = "…", description = "…"
snippets/<name>.toml          one snippet each, as in snippets.toml
runbooks/<name>.md            one runbook each
hosts/<name>.toml             one host list each (a group of the inventory)
rules/<name>.toml             one rule each, as in rules.toml (enabled = false)
host-info/<name>.toml         one host info entry each, as in host-info.toml
plugin-data/<plugin>/<key>.txt  one value of a plugin's store
```

- File names are lower-case letters, digits, `.`, `_` and `-` (Patina makes them
  from the item's name). The name inside the file is the item's name.
- Plugin data are values a plugin keeps in its store under keys starting with
  `shared/` (filter sets, for example). The file name is the key with every
  character other than letters, digits, `_`, `-` and `.` written as `%XX`
  (`shared/filters` → `shared%2Ffilters.txt`).
- Everything else in the repository (a README, CI files) is left alone. Files that
  do not fit (a link, a submodule, more than 256 KB, an item Patina cannot read) are
  skipped and counted. A `patina-library.toml` with a newer `format` makes Patina
  refuse the library until it is updated.

You can edit the repository with git as well: a hand-written file that means the same
item as Patina's is no change.

## Limits

- One item per file; at most 1000 items and 16 MB per library.
- The private clone may take at most 256 MiB on disk (history and files outside
  the layout count too). A fetch that grows it past that is stopped, the clone is
  removed and nothing is applied.
- A renamed item is a removal and a new item.
- Device-only host lists, host notes and connection types are not shared, and library
  updates never replace a host list marked "Only on this device", even one shared before.
- Removing an item here removes it from the library with your next publish (untick
  it in the publish list to keep it there).

## Security

- Network only on your click (and at start, if you switched that on), only to the
  URL you entered, only through your git.
- git runs without a shell, with `--` before its arguments, without hooks
  (`core.hooksPath=/dev/null`), without the `ext::` transport, with object checks,
  and without the `GIT_*` variables of Patina's environment (except `GIT_SSH`,
  `GIT_SSH_COMMAND`, `GIT_ASKPASS` and the author and committer name and e-mail).
- The clone is bare: the repository's files are never checked out on your computer.
- No password or token is stored; git asks your agent or credential helper.
- The system policy can forbid libraries or allow only certain URLs (see
  [System policy](policy.md#from-the-2x-keys-to-rules)).
