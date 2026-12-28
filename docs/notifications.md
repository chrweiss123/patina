# Notifications

Setting **Terminal → Notifications → Notify when long commands finish**
(`[notifications] enabled`, on by default). When a command that ran at least *N*
seconds (default 10, 1 to 3600) ends where you cannot see it (another tab or
window, another pane maximised, the hidden dropdown), the window you work in shows
a short notice at the bottom, "Command finished in web-01 (exit 0) · 42.0 s" or
"Command failed in …", for 8 seconds; a click on it (**Show pane**) brings the pane's
window forward, selects its tab and focuses the pane. Several commands that end
while the notice is shown are summed up ("3 commands finished · 1 failed"; the click
then goes to the first that failed). The pane is named by the name you gave it, the
host it was opened for, the `user@host` of its prompt or its tab's number; never by
the command or its output. A tab in the background is marked as well: a small check
in verdigris, a red warning sign after a failure, or a grey check when the exit code
is not known, in place of the close button, until you show the tab.

How the end of a command is recognised: by the
[shell integration](command-blocks.md#shell-integration) (with the exit code), or,
without it (an ssh session, a shell Patina did not set up), by a prompt with
`user@host` coming back after Enter (this needs
[Highlight user@host in the prompt](user-host.md); there is no exit code then). The duration is always measured by Patina.
Panes that show a remote host (opened through the host picker or a host group:
`ssh`, `tsh`) get the notice and the tab mark too, never a desktop notification: a
program on the other side can send any shell integration mark or print a prompt and
so make up a "finished command"; at worst that shows Patina's own notice.

**Also as a desktop notification** (`[notifications] desktop`, **off by default**,
shown while the notices are on): a long command of a local pane with the shell
integration then also sends a desktop notification, "Command finished" or "Command
failed (exit N)", while its pane is out of sight or the window is not focused. An
import that switches it on is marked "Check" in the import preview.

What is sent, and nothing else: the **program name** (the first word of the
command, without its path and quotes, never its arguments, and not leading `VAR=value`
assignments, which may hold secrets), the exit code, the duration and the pane
name if you gave it one. Never the output. All texts are stripped of control,
direction and markup characters and cut at 60 characters. The notification is
shown by running `notify-send` (libnotify) directly, never through a shell, with
fixed options and `--` before the texts, on its own thread and stopped after 3
seconds; if it is not installed or fails, nothing happens. At most one
notification per pane every 5 seconds and five per minute are sent.
