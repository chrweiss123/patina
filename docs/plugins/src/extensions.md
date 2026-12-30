# Menu entries, host cards, badges, header bar entries and shortcuts

API 4 (Patina 2.2) lets a plugin add to Patina's own interface. Each part is declared in the
manifest and has a right of its own, which the user sees in the install review and can switch
off. Without the right the plugin gets nothing of it. Every text is plain text in one line;
Patina cuts it to its limit and masks it in presentation mode.

```toml
api = 4
rights = ["palette", "menu.pane", "menu.selection", "menu.host", "hover.host", "pane.badge", "shortcut", "status.bar"]

[[command]]
id = "refresh"
title = "Refresh alarms"
shortcut = "ctrl+alt+j"        # API 4, right `shortcut`

[[menu]]                       # API 4, at most 8
id = "host-alarms"
title = "Alarms of this host"
title_de = "Alarme dieses Hosts"
on = "host"                    # "pane", "selection" or "host"
```

## Context menu entries

A `[[menu]]` table adds an entry to the context menu of panes. Its label is
“*plugin title*: *title*”. What `on` says decides when it shows and what a click hands over:

| `on` | Right | Shows | The `menu` call carries |
|---|---|---|---|
| `pane` | `menu.pane` | always | `live` |
| `selection` | `menu.selection` | with selected text | `live`, `selection` (at most 64 KiB) |
| `host` | `menu.host` | with a host name under the pointer, else for a pane to a host | `live`, `host` (without the user) |

```json
{"api":4,"call":"menu","menu":"host-alarms","on":"host","live":false,"host":"web01.example.org","lang":"en"}
```

Each right comes with entries of its kind, and entries with their right. The answer is a
command's: notices, a sidebar, text to type (with `pane.send`, and a live pane asks first). A
`menu` call makes no requests; use what the plugin keeps in its store or channels.

## Cards on host names

With `hover.host`, Patina asks the plugin while the pointer rests on a host name in a pane's
output (the names Ctrl+click finds; a name inside a URL is none):

```json
{"api":4,"call":"hover","host":"web01.example.org","lang":"en"}
```

The answer holds the card, or `{}` for none:

```json
{"card":{"title":"web01","lines":["2 open alarms","disk /var 91 %"],"level":"warning"}}
```

| Key | Rules |
|---|---|
| `title` | at most 60 characters shown |
| `lines` | at most 8, each at most 120 characters shown |
| `level` | `ok`, `info` (default), `warning`, `error` or `neutral` |

Patina keeps a card a minute, calls each plugin once at a time and at most 20 times a minute,
on a background thread. A `hover` call makes no requests. The card shows at the bottom of the
pane while the pointer stays on that name, with the plugin's title in front.

## Badges in pane headers

With `pane.badge`, the answer to a command, a menu entry or a background call (not a sidebar's
or a card's) may name badges for hosts:

```json
{"pane_badges":[{"host":"web01.example.org","text":"2 alarms","level":"error"}]}
```

Patina shows them in the header row of every pane connected to that host (compared without
case). The plugin does not learn which panes are open. An answer without `pane_badges` keeps
the badges; an empty list takes them away. At most 64 badges, each text at most 24 characters,
at most two changes a second. A broken badge refuses the whole answer.

## Entries in the header bar

With `status.bar`, the answer to a command, a menu entry or a background call (not a sidebar's
or a card's) may carry up to two short entries for Patina's header bar. They show beside the
meter, also while the meter itself is off:

```json
{"status_bar":[{"text":"3 open","level":"warning","tip":"Open alarms"},{"text":"night shift"}]}
```

| Key | Rules |
|---|---|
| `text` | at most 24 characters shown |
| `level` | `ok`, `info` (default), `warning`, `error` or `neutral` |
| `tip` | optional tooltip, at most 300 characters shown |

The tooltip starts with “Plugin: *plugin title*”. An answer without `status_bar` keeps the
entries; an empty list takes them away. At most two changes a second; a third entry or a
broken one refuses the whole answer. The user can hide a plugin's entries in Settings →
Performance meter. Entries are not clickable.

## Shortcuts

With `shortcut`, a `[[command]]` may name a default shortcut in the syntax of Patina's keyboard
settings (`ctrl+alt+j`). It needs Ctrl together with Shift or Alt: Alt+letter, F-keys and
Ctrl+arrows belong to terminal programs, and reserved keys such as `ctrl+c` are refused too.
The user may still give the command any free chord. It runs the command as the palette does,
so it also needs `palette`. The user changes or removes it in Settings → Keyboard shortcuts. Patina's own shortcuts always win; of two plugin commands with the same shortcut the
first keeps it, and the list says which one took it. A sidebar has no shortcut.

## Command palette and header element

Palette entries (`[[command]]`, right `palette`) and the plugin's clickable element in the
header (right `status`, see [Notices, header element](display.md)) stay as in API 3.

## API 5: colours and buttons

A plugin of API 5 may give badges, header bar entries and cards a `color` of their own (a colour
name as in [Sidebars](panels.md#elements), `yellow`, `orange` and `purple` included); it wins
over `level` (keep `level` for the meaning). A card may also have up to 4 buttons:

```json
{"card":{"title":"web01","color":"orange","lines":["1 alarm (critical)"],
  "actions":[{"id":"connect","label":"Connect","style":"primary"},
             {"id":"ack","label":"Acknowledge","color":"danger","variant":"soft"}]}}
```

| Key of a button | Rules |
|---|---|
| `id` | 1 to 64 letters, digits and `-_.:`, unique in the card |
| `label` | one line, at most 24 characters shown |
| `style` | `secondary` (default), `primary`, `danger` |
| `color`, `variant` | a colour of its own and `solid` (default), `soft` or `ghost`, as for sidebar buttons |

While the pointer is on the card, the card stays where it is, so its buttons can be reached. A
click calls the plugin:

```json
{"api":5,"call":"card_action","action":"connect","card":{"host":"web01"},"lang":"en"}
```

The answer is a command's that the user started: a send (with `pane.send`, a live pane asks
first; it types into the pane of the card), notices, the header element, and
[`open_panel`](panels.md#actions) for one of the plugin's own sidebars. A `card_action` call
makes no requests and needs `hover.host` like the card. An API 4 plugin's card with `color` or
`actions` (and a badge or entry with `color`) is refused, as before. SDK:
`Card::new("web01").color(Color::Orange).action(CardButton::new("connect", "Connect"))`, and
`Call::CardAction { action, host }`.

## API 6: IOC lookups

Patina's IOC card lists the IP addresses, domains, URLs, e-mail addresses and hashes found in a
pane ([SOC tools](https://github.com/chrweiss123/patina/blob/main/docs/soc-tools.md)). A plugin
of API 6 with the right `ioc.enrich` gets a "Look up with …" button there. Patina never asks
by itself: when the user clicks, the ticked values (at most 50), and only those, go to the
plugin:

```json
{"api":6,"call":"enrich","iocs":[{"type":"ipv4","value":"192.0.2.1"},
  {"type":"domain","value":"evil.example.com"}],"lang":"en"}
```

`type` is `ipv4`, `ipv6`, `domain`, `url`, `email`, `md5`, `sha1`, `sha256` or `sha512`; a
value arrives refanged (`hxxp://a[.]b` as `http://a.b`), at most 2,048 bytes. The plugin may
fetch from its approved servers first, as for a command (`fetched` with `"for":"enrich"`),
and then answers:

```json
{"enrich":[{"value":"192.0.2.1","verdict":"malicious","text":"Seen in 12 reports",
  "link":"https://intel.example.com/ip/192.0.2.1"},
  {"value":"evil.example.com","verdict":"unknown"}]}
```

| Key of an item | Rules |
|---|---|
| `value` | exactly a value of the call, each at most once |
| `verdict` | `malicious`, `suspicious`, `harmless` or `unknown` (default) |
| `text` | one line of plain text, shown cut to 120 characters |
| `link` | an `https` link that Patina would open from the terminal too, without user information (`user@`); its button names the host; opened only on the user's click |

An item with an unknown key or verdict, a value that was not sent, or a link that is not
allowed refuses the whole answer (it counts as the plugin's failure). `{"error":"…"}` is
shown in the card; an answer without `enrich` says nothing about any value. An `enrich`
answer cannot type, publish, open a sidebar or show notices. SDK: `Call::Enrich(iocs)` and
`Response::enrich(vec![Enrichment::new(value).verdict(Verdict::Malicious).text("…").link("https://…")])`.

## API 3 plugins

An `api = 3` manifest is read as before. It does not know the keys and rights above: a
`[[menu]]`, a `shortcut` or one of these rights refuses it.
