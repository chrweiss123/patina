# File browser

The file browser shows the folders of this computer and of the ssh hosts you have open, in
the sidebar at the right edge of the window. It previews text files and small images, copies
files between a host and this computer, puts `cd <folder>` into a pane's input, and renames
and deletes, each after a question.

Open it with **Ctrl+Shift+Alt+F** or "Show or hide the file browser" in the command palette;
the same again closes it. Escape gives the keyboard back to the terminal (the sidebar stays
open), a click into the sidebar takes it again.

## Places

The first list has **This computer** and the hosts of the open ssh panes (each once). Choose
one with the arrow keys and Enter, or a click. The file browser reaches a host over SFTP:

- Over the **shared connection** of the host's panes when Patina shares one (see
  [Shared ssh connections](ssh-sharing.md)), so no second login is needed.
- Otherwise with your key or agent. The file browser never asks for a password or a host
  key; without a shared connection, key or agent the connection fails and says why. Open a
  pane to the host first if you log in with a password.

Only one host is connected at a time: opening another one ends the first connection. tsh
(Teleport) hosts are not offered.

## In a folder

| Key       | Does |
|-----------|------|
| ↑ ↓ Home End | Move the highlight |
| Enter     | Open a folder, preview a file |
| Backspace | The folder above |
| D         | Download the file (from a host) |
| U         | Upload the file (from this computer) |
| C         | Put `cd '<folder>'` into the focused pane's input |
| F2        | Rename |
| Delete    | Delete |
| F5        | Read the folder again |
| Escape    | Close the preview or the question, then back to the terminal |

The buttons below the list do the same for the highlighted entry.

**Preview**: the first 64 KB of a text file, or a PNG image up to 1 MB and 2048 pixels a
side. Other files get no preview.

**Download and upload**: a download goes to the local folder you opened last (your home
folder at first), an upload to the host folder you opened last; the panel names both. The
progress shows below the path. One copy runs at a time.

**cd here** types `cd '<folder>'` (the highlighted folder, else the open one) into the
focused pane, or into its input editor, and gives the keyboard back to the terminal. It
never presses Enter: check that the pane is on the right host, then press Enter yourself.
A path with control characters is not typed.

**Rename and delete** always ask first, on this computer and on hosts: Ctrl+Enter or the
button confirms, Enter or Escape cancels. A folder is only deleted when it is empty; nothing
is deleted recursively.

## Following the pane's folder

While the file browser is open, it shows the folder of the focused pane whenever that
changes (a `cd`, or a click into another pane):

- **A local pane**: the folder the system knows for the shell, or the folder its shell
  reports with OSC 7 (`file://host/path`, as many prompts send it) when that is the same
  folder under another name (a link). A folder reported while ssh, mosh or another program
  ran in the pane is never taken for one of this computer, also after it ended. With a remote
  program in the foreground (`ssh`, `mosh`, `et`, `telnet`, `nc`, `socat`, `docker exec`,
  `kubectl exec`, `tmux` …) a local pane is not followed.
- **An ssh host pane**: the folder the shell on the host reports with OSC 7, only when the
  host named in it is the pane's own host, and only while the file browser is connected to
  that host (open it once under Places). The file browser never connects by itself, and never
  to a host named in a pane's output.

It does not follow while a question, a new name, a copy or a preview is open; the change is
taken once that is over. Moving around in the file browser yourself is not undone: it only
follows the next change. A folder that cannot be listed leaves the file browser where it
is. Following only changes the folder shown: downloads go to the local folder you opened
yourself. Switch it off in Settings → Terminal → Shell, "File browser follows
the pane's folder" (`[terminal] files_follow = false`).

## Limits

- At most 5000 entries of a folder are listed. Names that are not valid UTF-8 or that
  contain a slash are not shown (the panel counts them).
- An upload over an existing file writes a new file beside it first; only the complete copy
  takes the name, with the old file's permission bits but not its owner. Without
  `posix-rename@openssh.com` on the host, the old file is removed right before the rename.
- A download takes at most the size the host states for the file plus 1 MiB (a file that grows
  meanwhile); a host that sends more gets an error and the partial file is removed.

## Security

- ssh is started without a shell; host and user are checked as for every host pane, and
  ssh runs with `BatchMode=yes`, so it can never ask for anything.
- Everything a host sends is checked against fixed limits (packet size, name length, number
  of entries, preview and image size) before it is used.
- Nothing changes on a host unless you upload, rename or delete; rename, delete and
  replacing an existing file ask first.
- A download never replaces a file without asking. It is written to a new private file
  (mode 0600) and only then given its name; a link at that name is never followed. An
  upload does not replace a link on the host either.

## As a module

The file browser is a module (Settings → Plugins & modules → Modules, "File browser"). Switched off, its command and shortcut
are gone, the panel closes in every window and drops its listing, its ssh sessions and its running
copies, and the folder-follow setting does nothing. The "Preview in pane" button needs the
[file preview](file-preview.md) module. See [Modules](modules.md).
