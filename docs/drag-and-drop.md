# Drag and drop

Drop files from your file manager onto a pane:

- On a **local pane** the paths go into the pane's input, each as one shell word in single
  quotes with a space after it. Patina never presses Enter: read the line, then press Enter
  yourself.
- On a pane Patina **connected to an ssh host** a card asks for the folder on the host and
  uploads the files over SFTP.

The drop goes to the pane under the pointer and only to that one: a broadcast never applies.
The pane gets the keyboard focus.

## Local panes

`/home/me/My Files/it's.txt` becomes `'/home/me/My Files/it'\''s.txt' `. With the input
editor switched on, the text goes into the editor. Several files give several words on one
line.

A path with a control or invisible character (a line break, an escape character, a
direction mark) is not typed; a notice says how many were left out. The other files of the
same drop are still typed.

## Upload to a host

The card lists the files (one card for all files of a drop; more files dropped on the same
pane while the card waits join it) and has a field for the folder on the host. It starts
with your login folder on the host; `~` and `~/…` mean that folder, a relative path is
relative to it. Enter or **Upload** starts the copy; the card shows the progress.

- A file that exists in the folder is never replaced without asking: after the copy the card
  lists those files, **Replace** (Ctrl+Enter) replaces them, **Keep them** (Enter, Escape)
  leaves them as they are. A link on the host is never replaced (its target would be).
- A replaced file keeps its old content until the new copy is complete: the copy goes to a
  new file beside it, which takes the old file's permission bits (not its owner) and then its
  name (in one step where the host's SFTP server offers `posix-rename@openssh.com`, as
  OpenSSH's does; otherwise the old file is removed right before the rename).
- **Cancel** (Escape) during the copy stops it. A file this copy created is removed from the
  host again; a file you chose to replace stays as it was.
- Folders and special files are not uploaded; links are followed (the file they point to is
  uploaded under the link's name).
- On a **live host** (see [Live hosts](live-hosts.md)) the card is red: only Ctrl+Enter or
  the **Upload to live host** button uploads, Enter in the field does not.

The connection is the file browser's (see [File browser](file-browser.md)): `ssh -s … sftp`
over the host's shared connection when there is one, with `BatchMode=yes`, so it never asks
for a password or a host key. Without a shared connection, key or agent the card says why
the connection failed.

## Panes that take no drop

- **tsh** (Teleport) and **tmux** panes: a notice says so.
- A local pane in which you started `ssh` or `tsh` yourself: a path of this computer means
  nothing on the other side. Open the host from Patina (host picker, host list) to upload.
- While a dialog or card is open, a drop is ignored with a notice.

Plugin files and export files of the settings keep their own meaning: dropped anywhere on
the window they open the plugin install or the import, never an upload.

## Limits

- **X11 only.** On Wayland the window toolkit (winit) reports no file drops at all; run
  Patina under X11 or XWayland to use drag and drop.
- The window system tells Patina where the pointer is only when it comes back into the
  window after the drop, so the files wait a quarter of a second for that. Without it they
  go to the focused pane; the upload card always names the host.
- No highlight of the target pane while dragging: the window system reports no positions
  during a drag.
- The folder field is not offered while presentation mode is on: the folder is shown masked
  and the upload goes to the login folder (or the folder typed before). Switch the mode off
  to type another folder.

## Security

- Nothing is typed with Enter; a path is quoted as one word for a POSIX shell (bash, zsh,
  dash) and for fish.
- Uploads create new files with `O_EXCL` (mode 0600 on the host).
- ssh is started without a shell; host and user are checked as for every host pane.
- Presentation mode masks the host, the file names and the folder on the card and in its
  notices.
