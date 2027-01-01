# Persistent sessions

With persistent sessions your shells and ssh connections keep running when
Patina closes or crashes. A small background service started by Patina holds
them. The next start brings back the windows, tabs and splits, with the
output the shells printed in the meantime.

The feature is off by default.

## Switching it on

Settings, General, **Keep shells running in the background**, or in
`config.toml`:

```toml
[general]
persistent_sessions = true
```

It applies to shells opened from then on. Shells that were already open stay
in the window and end with it. An import that switches it on is
marked "Check" in the import preview.

## Closing Patina

When closing the last window would end Patina, Patina asks **Keep your shells
running?** first:

- **Keep running**: Patina closes and the shells keep running in the
  background. Running programs and protected tabs are not asked about, because
  nothing ends. Running SSH tunnels still stop with Patina, and Patina asks
  about them as usual.
- **End all**: the usual questions follow (protected tabs, running programs,
  tunnels), then Patina closes and the shells end.
- **Cancel**: nothing closes.

If another window opened while the question was shown, closing this window
would no longer end Patina: **Keep running** then closes nothing, and a notice
says so.

Closing a tab, a pane or a window that is not the last one asks nothing new;
its shells end as usual. This also holds for the last tab: closing it ends its
shells and Patina, without the question. When Patina is ended with SIGTERM or SIGHUP (for
example at logout), the shells keep running.

## Coming back

The next start of Patina brings the kept shells back on its own, in the
windows, tabs and splits they had. Each shell shows its last output (up to
4 MiB per shell), and host panes are connected because their ssh connection
never ended. A notice says how many shells came back. The saved session and
the start layout are not opened then, and no restore offer appears.

What does not come back:

- shells that ended while Patina was closed;
- command blocks and images, except as far as the kept output reaches back;
- the exact screen of full-screen programs, which redraw themselves at the
  next key or resize. Their alternate screen, mouse and paste modes come back
  even when the kept output no longer reaches back to where they were set.

Output is wrapped again at the window's current width.

Your paired devices can open the kept shells too, as far as you allow it (see
[Shells of a paired device](remote-devices.md#shells-of-a-paired-device)).

Kept shells start with the environment of the Patina that started the
service (for example the `PATH` of a virtual environment it was launched
from), not with that of a later start.

## When the shells end

The kept shells end when:

- you choose **End all**, or close their tab, pane or window;
- you log out (the service ends with your login, also when lingering
  (`loginctl enable-linger`) keeps your other user services running);
- your runtime folder (`$XDG_RUNTIME_DIR`) goes away;
- the administrator forbids the feature (within a few seconds, also while
  Patina is closed).

The service also ends by itself when no shells are left and no Patina is
connected.

## Limits

- Only the first Patina (the one that owns the [session](session.md)) keeps
  shells; a separate Patina (`--new-instance`) runs its shells in its own
  window.
- [Evidence logs](evidence-log.md) do not record while Patina is closed.
- Without `$XDG_RUNTIME_DIR` the feature is not available.
- Kept shells beyond the most panes this start can open (it depends on the
  limit of open files) get no pane. A notice says how many; they keep running,
  end with **End all** like the others, and come back at a later start that
  has room for them.
- If a newer Patina starts while an older version still keeps shells, those
  shells stay in the background until you log out, and a notice says so.

## Security

The service runs as you and writes nothing to disk: the kept output stays in
its memory. It opens no network connection, unless **Also while Patina is
closed** is on (see [Reachability](remote-paths.md#reachability)): then, while
no window is open, it lets your own paired devices reach the kept shells. Its socket
`$XDG_RUNTIME_DIR/patina/sessions.sock` is only open to your user. Like tmux
or screen, any program running as your user can attach to the kept shells.
Keep the feature off if that matters. More in [Security](security.md).
Administrators can forbid the feature with the
[system policy](policy.md#from-the-2x-keys-to-rules) (`[sessions] persistent = false`).
