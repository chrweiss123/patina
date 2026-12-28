# Watch mode

Watch mode runs one command again and again in a pane, every few seconds,
and shows what changed since the run before, like `watch -d`, but inside the
pane you already have open (also over ssh, in the remote shell).

## Starting a watch

Open it with **Watch command…** in the context menu of a pane or in the
command palette (it has no shortcut). The form asks for:

- **Command**: one line. It is filled with the command of the selected
  command block, else the newest one, else left empty.
- **Every (seconds)**: from 1 to 3600 seconds (default 2).
- **Stop when a run fails (exit code other than 0)**: off by default.

**Start watch** sends the first run right away if the shell waits for a
command. Each run goes into the pane's shell like a typed command followed by
Enter; it never goes to other panes, not even during a broadcast.

## While it runs

A bar below the terminal shows **Watching**, the command, the interval and
what happens now (the next run in a few seconds, a run that is running, or
waiting for the shell). Its buttons:

- **Show** opens the runs: the output of the newest run, with the lines that
  changed since the run before highlighted (a new line in green, the changed
  characters of a line in copper), and how many lines changed or are gone.
  **Older**, **Newer** and **Newest** (or Left, Right, Page Up, Page Down and
  End) step through the runs kept.
- **Stop** stops the watch. A run that is under way is not interrupted.

Once stopped, the bar says why and offers **Show** and **Close** (which
forgets the runs). **Watch command…** opens the form again with the same
command and interval. In the context menu and the palette the entry reads
**Stop watch** while a watch runs.

A run is sent only while the shell waits at its prompt with an empty command
line and no question about the pane is open. If you are typing, or the
previous run is still running, the next run waits; runs never pile up. The
next run is due one interval after the last one was sent.

## Requirements

Watch mode needs the [shell integration](command-blocks.md#shell-integration) (the
command marks, OSC 133) in the pane: they tell where a run's output starts and ends
and give its exit code. Without them the form says so and does not start.
Full-screen programs (vim, less) hold the screen: no run is sent then.

## Limits

- One watch per pane. Closing the pane ends its watch.
- At most 100 runs and 4 MiB of output are kept per watch (the oldest go
  first); the output of one run is cut at 256 KiB, and the card shows at most
  500 lines of a run.
- Each run scrolls the pane to the bottom, like typing would.
- The runs and their output stay in memory only; nothing is written to disk
  (an [evidence log](evidence-log.md) you started records them like any other
  output).

## Security

- On a [live host](live-hosts.md) the form shows a warning (and the rule of
  the live host guard the command matches, if any), and **Start watch** stays
  disabled until you switch on **Run it on the live host**.
- If the pane goes to a live host later (for example you start ssh to one
  between two runs), a watch that was not confirmed for that live host stops
  before its next run. A confirmation holds only for the host the form named.
- Nothing runs before you press **Start watch**. A watch never starts by
  itself: not at launch, not from a session, a layout, a rule or a plugin.
