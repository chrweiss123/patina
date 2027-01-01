# Workspaces

A workspace bundles what belongs to one piece of work: a saved
[layout](layouts.md), the hosts you usually open with it, the
[snippets](snippets.md) you need there and a few environment variables for new
local shells.

## Switching

* **Ctrl+Shift+Alt+W** or "Switch workspace…" in the
  [command palette](command-palette.md) lists the workspaces; the active one
  is marked. Each workspace also has its own palette entry
  ("Switch to workspace: …").
* Switching makes the workspace the active one and opens its layout. **Your
  tabs stay:** the layout's tabs are added after the ones there are, as
  "Open layout" does. Nothing is closed, nothing that runs is lost. Host panes
  of the layout open disconnected.
* Its hosts (its own entries and the hosts of the host lists it names) fill the
  "Open hosts" dialog. **Nothing connects before you press Open**; the usual
  host checks apply. A host list or layout that no longer exists is named in a
  notice.
* While a workspace is active, the palette and "Snippets…" offer only its
  snippets (if it names none: all of them; snippets of plugins always), and
  every new local shell gets its environment variables.
* "Leave workspace “…”" in the palette ends this: all snippets again, no
  workspace variables for new shells. Shells that already run keep what they
  were started with.
* The active workspace is not remembered: after a restart none is active.
  Renamed, it stays active; deleted, none is active (a workspace that gets its
  name later is not active until you switch to it).

## Making and editing workspaces

* "Save current as workspace…" in the palette saves the tabs of the window as a
  new layout and makes a workspace that opens it (with the hosts, snippets and
  variables of the active workspace, if one is active). The settings then show
  it, with the cursor in its name.
* **Settings, General, Layouts & workspaces, Workspaces**: add ("New workspace"), rename, delete
  (asks first), and choose the layout, the hosts (one `host` or `user@host` per
  line), the host lists and the snippets (one name per line) and the
  environment variables (one `NAME=value` per line). A list with a line that is
  not valid is not applied; the page names the line.
* A layout that is renamed keeps its workspaces. A layout, host list or snippet
  that no longer exists is simply left out when you switch (a missing layout is
  named in a notice).

## Environment variables

Names use letters, digits and `_` and do not start with a digit; at most 32
variables and 1024 characters per value, no control characters. The names a
[profile](profiles.md) may not set are refused here too (`LD_*`, `BASH_ENV`,
`PROMPT_COMMAND`, `PS1`, `HOME`, `PATINA_*`, …). The variables are handed to the new
shell directly, never through a shell command line; a workspace variable wins
over a profile variable of the same name.

**Do not put secrets here.** The file is plain text. Keep passwords and tokens
in your password manager or the keyring of your desktop.

## The file

Workspaces live in `$XDG_CONFIG_HOME/patina/workspaces.toml` (mode 600, folder
700, written atomically; at most 50 workspaces, 64 hosts, host lists and
snippets each). A workspace with anything doubtful in it (a name used twice, a
host that is not valid, a variable that is not allowed, too many entries) is
left out with one notice, and the file is kept as `workspaces.toml.bak` before
Patina rewrites it. Notices and the log carry counts only, never names, hosts or
values.

```toml
version = 1

[[workspace]]
name = "Lab"
layout = "Lab desk"
hosts = ["web1", "root@db.lab"]
host_lists = ["Lab hosts"]
snippets = ["Disk usage", "Restart web"]
env = ["KUBECONFIG=/home/me/.kube/lab", "STAGE=lab"]
```

[Export and import](export-import.md) carry the workspaces (area
"Workspaces"), without their environment variables.

## Limits

* One workspace is active for the whole application, not per window.
* Only new local shells get the variables; ssh sessions and running shells do
  not.
