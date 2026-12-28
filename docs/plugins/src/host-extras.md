# Host extras: subtitle and severity badge

A plugin with the right `hosts` and `api = 3` in its manifest can tell more about each host than
how to reach it: a one-line **subtitle** and a **severity badge**. Quick connect and the host
cockpit show them in the host's row. Typical use: a monitoring or alarm plugin that offers the
hosts with open alarms ("3 open alarms · last 10:42", badge "2 crit" in red).

No extra right and no extra question: the extras are part of the `hosts` answer.

## The answer

```json
{"hosts":[
  {"name":"cam-7.example.org","subtitle":"3 open alarms · last 10:42",
   "severity":"critical","badge":"2 crit"},
  {"name":"cam-8.example.org","subtitle":"all quiet"},
  {"name":"db-1.example.org","severity":"warning"}
]}
```

| Field | Value | Shown |
|---|---|---|
| `subtitle` | text, one line | after the host in quick connect, as a third line in the cockpit; at most 160 characters (a longer one is cut with `…`) |
| `severity` | `none` (default), `info`, `warning`, `critical` | a badge in the theme's colours: info blue, warning copper, critical red |
| `badge` | short text, such as `2 crit` | the badge's text; at most 24 characters. Without it the badge says `info`, `warning` or `critical` (translated) |

In Rust:

```rust
use patina_plugin_sdk::{Host, Severity};

Host::new("cam-7.example.org")
    .subtitle("3 open alarms · last 10:42")
    .severity(Severity::Critical, Some("2 crit"))
```

## Rules

- The texts are made one line: line breaks and runs of spaces become one space, control
  characters and characters that reorder or hide text (bidi controls, zero-width characters)
  are removed. An empty text counts as none.
- An extra never costs the host: an unknown `severity` counts as `none`, a field that is not
  text is ignored, and the host is listed as without it.
- `badge` without a `severity` (or with `none`) is not shown.
- The host cockpit's search also finds a host by its subtitle, its badge text and the word of
  its severity: searching `critical` lists every critical host, whatever its badge says.
- A host that several sources list (say the history and your plugin) is one row in the cockpit;
  it shows the extras of the first source that gave some.
- New in API 3: a plugin with `api = 1` or `api = 2` may send these fields, Patina ignores them,
  and its hosts show exactly as before.

## Presentation mode

The subtitle and the badge text go through presentation mode's masking like every other text:
host names, addresses, users, tokens and your own patterns in them are hidden while the mode is
on.

## Updating the extras

Patina asks for the hosts each time quick connect or the host cockpit opens (and on "Read again"
in the cockpit). Keep the answer fast: the source waits at most 5 seconds for the plugin. A
plugin that fetches its data from a server keeps the last result in its state and answers from
it.
