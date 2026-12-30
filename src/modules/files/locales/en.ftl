# SPDX-License-Identifier: GPL-3.0-or-later
module-title = File browser
module-summary = A side panel with the files of the pane's folder, on this computer or on an ssh host.
module-short = File tree that follows the pane
module-adds = The file panel, the command and shortcut that show or hide it and its settings.
cmd-files-toggle = Show or hide the file browser

# files
a-copy-is-under-way-wait-for-it-to-end = A copy is under way; wait for it to end.
the-host-of-this-copy-is-no-longer-connected = The host of this copy is no longer connected.
downloading-name = Downloading { $name }…
uploading-name = Uploading { $name }…
open-a-host-first-uploads-go-to-the-folder = Open a host first: uploads go to the folder opened there last.
this-path-has-control-characters-it-is-not = This path has control characters; it is not typed.
choose-enter-open-esc-terminal = ↑↓ choose · Enter open · Esc terminal
all-places = All places
folder-above = Folder above
done-of-total = { $done } of { $total }
this-folder-is-empty = This folder is empty.
only-the-first-count-entries-are-listed = Only the first { $count } entries are listed.
count-entries-with-unusable-names-are-not = { $count ->
    [one] 1 entry with an unusable name is not shown.
   *[other] { $count } entries with unusable names are not shown.
}
enter-open-up-d-download-u-upload-c-cd-f2 = Enter open · ⌫ up · D download · U upload · C cd · F2 rename · Del delete
cd-here = cd here
download = Download
downloads-go-to-folder = Downloads go to { $folder }
uploads-go-to-host-folder = Uploads go to { $host }:{ $folder }
open-a-host-to-upload-to-it = Open a host to upload to it.
preview-in-pane = Preview in pane
rename = Rename
the-hosts-of-open-ssh-panes-are-listed-here = The hosts of open ssh panes are listed here too.
delete-name-on-place-this-cannot-be-undone = Delete “{ $name }” on { $place }? This cannot be undone.
only-an-empty-folder-can-be-deleted = Only an empty folder can be deleted.
rename-name-to-new-on-place = Rename “{ $name }” to “{ $new }” on { $place }?
name-exists-already-there-replace-it = “{ $name }” exists already there. Replace it?
ctrl-enter-confirms-enter-or-esc-cancels = Ctrl+Enter confirms · Enter or Esc cancels
new-name-for-name = New name for “{ $name }”:
too-large-for-a-preview = Too large for a preview.

# browser
the-file-browser-works-with-ssh-hosts-only = The file browser works with ssh hosts only.
no-sftp-connection-reason = No SFTP connection: { $reason }
no-sftp-connection-the-host-does-not-offer = No SFTP connection: the host does not offer SFTP.
that-name-exists-already = That name exists already.
this-name-cannot-be-used-on-this-computer = This name cannot be used on this computer.
the-host-does-not-say-how-large-the-file-is = The host does not say how large the file is.
the-host-sent-more-than-the-size-it-stated = The host sent more than the size it stated ({ $size }); the download was stopped.
only-files-can-be-copied = Only files can be copied.
cancelled-the-incomplete-file-was-removed = Cancelled: the incomplete file was removed from the host.
no-free-name-for-the-new-copy-on-the-host = No free name for the new copy on the host.
cancelled-the-file-on-the-host-was-left-as-it = Cancelled: the file on the host was left as it was.
the-old-file-was-removed-but-the-new-copy = The old file was removed, but the new copy could not take its name ({ $error }); it is on the host as { $file }.
type-a-name = Type a name.
a-name-cannot-contain-a-slash-or-control = A name cannot contain a slash or control characters.
