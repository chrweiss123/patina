# Host info: notes and documentation links

Host info keeps longer notes and documentation links for hosts, host name
patterns and host lists or groups. (The short one-line [host notes](hosts.md#host-notes)
beside a host stay as they are.) "Host note…" of the context menu edits the entry `Note: <host>`
in its own [editor](hosts.md#the-note-editor).

## Where it shows

- **When a host pane opens:** a card at the top right of the pane with every
  entry that fits the host, warnings first. The × closes it; it does not come
  back by itself.
- **Context menu → "Open documentation"** (also in the
  [command palette](command-palette.md)): with one link it opens that link in the
  browser, with several the card shows them all to pick one. The entry is only
  there when the host info of the pane has a link.
- **[Host picker](hosts.md) (Ctrl+Shift+H):** a host whose host info has links
  shows a pill in its row. A click opens the one link, or with several lists them
  below the hosts to pick one.
- **[Host cockpit](host-cockpit.md):** a host with host info has an "Info" or
  "Warning" badge; the highlighted host (its host card) shows the notes and the
  link buttons.

The browser opens only when you click a link (a link in the text, a link button,
the menu or palette entry, a picker pill), only for `http` and `https` addresses, and never
through a shell. As for a link in the terminal, Patina asks first when a label
names another host than the link, when the host has international characters,
or when the address carries user information (`https://name@host`). In [presentation mode](presentation-mode.md) the texts and links
are hidden; only the level and the name show.

## The file

Host info lives in the `info` list of `inventory.json` next to `config.toml`
(`~/.config/patina/inventory.json`), see [Hosts](hosts.md#the-host-inventory). Patina reads
the file again when its modification time changed (within two seconds, and when the window
gets the focus). It does not read the `host-info.toml` of earlier versions.

```json
{
  "version": 1,
  "info": [
    {
      "name": "Web servers",
      "hosts": ["web01", "web-*"],
      "groups": ["production"],
      "level": "warning",
      "text": "Maintenance window **Tuesdays 6:00**: ask in `#ops` first.\n- Restart: [runbook](https://wiki.example.org/web/restart)",
      "links": ["Wiki https://wiki.example.org/web", "https://bookstack.example.org/books/web"]
    }
  ]
}
```

- `hosts` are host names or globs (`*` and `?`); `groups` are groups of the inventory (the
  old host lists) and tab groups. `level` is `"info"` (the default) or `"warning"`.
- `name` (at most 80 characters) is required and must be unique (case does
  not matter). An entry needs at least one entry in `hosts` or `lists` and a
  `text` or a link. Matching works as for [snippet scopes](snippets.md).
- `text` is Markdown: `#` headings, paragraphs, list items (`-`, `*`, `+`,
  `1.`), fenced code blocks, `**bold**`, `*italic*`, `` `code` `` and
  `[label](https://…)`. Everything else shows as written. At most 8000
  characters; control and invisible characters are removed.
- `links`: at most 16, each an `http` or `https` address, optionally after a
  label (`"Wiki https://…"`).
- An entry that breaks a rule is left out and a notice says how many were; the file is
  copied to `inventory.json.bak` before Patina rewrites it. At most 500 entries.

## Team library

Host info is a content type of the [team library](team-library.md): each entry
is one file `host-info/<name>.toml` (the entry as TOML: `name`, `hosts`, `lists`, `level`, `text`, `links`). "Add to library"
offers your entries; a fetch shows what would change and applies only after
your review, with conflicts per entry. A library never writes over an
`inventory.json` Patina cannot read.
