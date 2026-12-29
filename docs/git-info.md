# Git info

In a local pane whose folder is inside a Git repository, the pane's header row shows what Git
knows about it:

- a pill with the **branch** (or the commit of a detached HEAD), **↑ ahead** and **↓ behind**
  the upstream branch, and the number of **changed files** (`main ↑1 ↓2 · 3 changed`);
- beside it the **last commit**: short hash and subject.

Hover over it for everything in words: branch, upstream, ahead/behind, changed files and the
whole subject of the last commit.

The folder is the one the pane's shell is in right now. Patina asks the system for it, so it
works with every shell and needs no prompt setup (Patina does not read the OSC 7 sequence some
prompts send).

## When it is updated

- when the shell changes into another folder (`cd`), seen within about two seconds;
- after a command ended (with the [shell integration](command-blocks.md#shell-integration), or an estimated
  command block);
- at most once every two seconds per pane, and only for the panes of the tabs you see. A tab in
  the background catches up when you show it.

Changes made outside the pane (by an editor in another window, say) show after the next command
in the pane.

## Switching it off

Settings → Terminal → Advanced → **Git info in the pane header**, or in the
[configuration file](configuration.md):

```toml
[terminal]
git_info = false
```

It is on by default. Without a `git` program on `PATH` nothing is shown, and nothing runs.

## Plugins

A plugin you granted the right `pane.git` (see [Plugins](plugins.md)) gets the branch, the
upstream's branch name and the remote's host and repository path of the active pane, as the
Git info found them: never a user name or password from the remote's address. The official
plugin **GitHub** uses it to show the pull request and CI status of your branch. With the Git info switched off, plugins get nothing.

## Limits

- Local panes only. Panes of hosts, tmux panes, SSH tunnel consoles, and panes with a remote
  program in the foreground (`ssh`, `tsh`, `mosh`, `et`, `telnet`, `docker exec`, `kubectl
  exec`, `tmux` …) or a prompt of another host show nothing: their folder on screen is not the
  one on this computer.
- A status with more than about 1 MiB of output (tens of thousands of changed files), or one
  that takes longer than three seconds, shows nothing.
- Changes inside submodules are not counted (a submodule at another commit is).
- Git 2.26 or newer (older versions cannot tell where a setting comes from: no Git info then).
- Repositories of other users are refused by Git itself (`safe.directory`); folders you cannot
  read are never looked at.

## Security

- **Read only, local only.** Patina runs exactly three Git commands, with fixed arguments and
  without a shell: `git config -z --show-scope --list` for the remotes, upstreams and filters,
  `git status --porcelain=v2 --branch` and `git log -1`. It never fetches, pulls, pushes or
  writes; a test checks every command against a list of read-only ones, and another one that a
  repository is byte for byte the same afterwards.
- `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0` keep `git status` from rewriting the index;
  `GIT_NO_LAZY_FETCH=1` and an empty `GIT_ALLOW_PROTOCOL` keep a partial clone from fetching
  missing objects; `GIT_TERMINAL_PROMPT=0` makes sure Git never waits for input;
  `--no-show-signature` keeps `git log` from running gpg.
- **Nothing from the repository runs.** A `.git` folder can come from anywhere (an unpacked
  archive, a copied folder), so no command its configuration names is started:
  `core.fsmonitor=false` stops a file system monitor, every filter driver the repository defines
  itself gets an empty `clean` and `process` command for `git status` (a driver whose name holds
  `=` cannot be switched off that way: such a folder shows no Git info), and
  `safe.bareRepository=explicit` refuses a bare repository checked in as plain files. Filters
  from your global or system configuration (such as Git LFS installed with `git lfs install`)
  still work; one set up only in the repository (`git lfs install --local`) is switched off, so a
  file whose stat data changed may count as changed.
- Every command has a time limit and a cap on its output (see [Limits](#limits)), runs in the
  background and never holds up the window.
