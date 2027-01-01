# Command palette

Ctrl+Shift+P opens one search over everything Patina can do: all [commands](commands.md)
that apply to the focused pane (with their current shortcuts, also rebound ones), broadcast, evidence log,
profiles, [snippets](snippets.md), plugin commands, layouts, workspaces, SSH
tunnels, VPN profiles, tmux, open and recently closed tabs, bookmarks, the
settings pages, colour schemes and saved host lists. Type to filter: a fuzzy
match on the title in English and German alike, matched letters are
highlighted. Without a query the entries you ran last come first.

- Up / Down (wrapping), PageUp / PageDown, Home / End move, Enter or a click
  runs the entry, Esc closes. The palette closes first, then the entry runs.
- Commands that cannot do anything right now (their `when` is false) or whose module is off
  are not listed (prompt jumps
  without command marks, Copy without a selection, tab and pane moves with only
  one tab or pane). The word editing keys are not listed: they are key presses
  for the shell, not commands.
- A host list opens the "Open hosts" dialog filled with that list; nothing
  connects until you press "Open" (see [Open a host list](hosts.md#open-a-host-list)).
- "What's new" shows the release notes (see [What's new](updates.md#whats-new)).
- With [SSH tunnels](tunnels.md) set up: "SSH tunnels…" opens their list, and
  "Start tunnel “…”", "Stop tunnel “…”" and "Reconnect tunnel “…”" act on one
  directly (a tunnel the system policy does not allow is not offered).
- Per paired device: "Kept shells on “…”…" lists that device's kept shells on the
  Relay & sharing page (see [Shells of a paired device](remote-devices.md#shells-of-a-paired-device)).
