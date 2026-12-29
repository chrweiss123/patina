# Settings fields

A plugin can have up to 16 settings fields (API 2, Patina 0.12; 64 from API 4). You describe them in the
manifest; Patina builds the plugin's settings page from them (Settings → Plugins → the tile's
**Settings…**), checks every value and sends the saved values in every request.

## A field per type

```toml
[[setting]]
key = "path"                              # [a-z0-9][a-z0-9-]{0,39}, unique
type = "text"
label = "Path of the alarm list"          # at most 60 characters
label_de = "Pfad der Alarmliste"          # optional
description = "Where the open alarms are." # optional, at most 200 characters
description_de = "Wo die offenen Alarme liegen."
default = "/api/v1/alarms"                # default ""
required = true                           # default false: empty is allowed
max_length = 100                          # 1 to 512, default 200
pattern = "/[A-Za-z0-9/_.-]*"             # optional: the whole value must match

[[setting]]
key = "min-count"
type = "number"                           # a whole number
label = "Show from"
default = 1                               # required
min = 1                                   # required
max = 1000                                # required; min ≤ default ≤ max
unit = "alarms"                           # optional (API 4): after the field, at most 12 characters
unit_de = "Alarme"                        # optional (API 4)
section = "Display"                       # optional (API 4): see Sections
section_de = "Anzeige"

[[setting]]
key = "show-zero"
type = "switch"
label = "Show when no alarm is open"
default = false                           # default false

[[setting]]
key = "severity"
type = "choice"
label = "Count from severity"
options = ["minor", "major", "critical"]  # 2 to 16 values, each like a key, unique
option_labels = ["Minor", "Major", "Critical"]      # optional, one per option, at most 60 characters
option_labels_de = ["Gering", "Hoch", "Kritisch"]   # optional
default = "minor"                         # required, one of options

[[setting]]
key = "hosts"
type = "list"                             # one entry per line on the page
label = "Only these hosts"
default = []                              # default []
required = false                          # true: at least one entry
max_items = 32                            # 1 to 64, default 16
max_length = 253                          # per entry, 1 to 256, default 100
pattern = "[A-Za-z0-9._-]+"               # optional: every entry must match

[[setting]]
key = "ticket-token"
type = "secret"                           # kept in the keyring, never sent to the plugin
label = "Ticket system token"
header = "X-Api-Key"                      # as in [secret]: header, prefix, hosts
hosts = ["tickets.example.com"]
```

| Type | Extra keys | Value in the request |
|---|---|---|
| `text` | `default`, `required`, `max_length`, `pattern` | string |
| `number` | `default`, `min`, `max`, `unit`, `unit_de` (API 4) | whole number |
| `switch` | `default` | `true` / `false` |
| `choice` | `options`, `option_labels`, `option_labels_de`, `option_colors` (API 5), `default` | string (one of `options`) |
| `multi` (API 5) | `options`, `option_labels`, `option_labels_de`, `option_colors`, `default` (a list) | array of strings (each one of `options`, each once) |
| `list` | `default`, `required`, `max_items`, `max_length`, `pattern` | array of strings |
| `secret` | `header`, `prefix`, `hosts` | never sent ([Secrets](secrets.md)) |

Every field has `key`, `type`, `label` and optionally `label_de`, `description`,
`description_de` and (API 4) `section`, `section_de`. A key that does not belong to the type
(such as `min` on a text) refuses the manifest, as do the API 4 keys in an older manifest.

## Sections

From API 4 on, `section` (at most 60 characters) groups fields: fields in a row with the same
section share a card with the section as its title. Fields without one stand on their own.

## API 5: colour dots and multi-selects

From API 5 on, a `choice` may give each option a colour dot, and the type `multi` lets the user
pick several options:

```toml
[[setting]]
key = "level"
type = "choice"
label = "From level"
options = ["4", "5", "6", "7", "8"]
option_colors = ["info", "yellow", "orange", "danger", "purple"]
default = "5"

[[setting]]
key = "teams"
type = "multi"
label = "Teams"
options = ["ops-day", "ops-night", "db"]
option_labels = ["Day", "Night", "Databases"]
default = ["ops-night"]
```

- `option_colors`: one colour name per option, as in [Sidebars](panels.md#elements)
  (`default`: no dot). Choices with dots show as segments (up to 6 options), more as a
  dropdown with the dot of the chosen option before it.
- `multi`: 2 to 16 options like a choice; the value is a list of option values, each once
  (`default` may be empty). It shows as a group of chips; the saved file and the request carry
  the list (`request.setting_list("teams")` in the SDK). It can never be a secret.
- An older manifest with `option_colors` or `type = "multi"` is refused, as before.

## Rules

- At most 16 fields (API 4: 64), at most 3 of them secret.
- Texts and list entries are one line, without control or invisible characters; lengths count
  characters.
- `pattern` is a regular expression of at most 200 characters, matched against the whole value
  (Patina puts `\A(?:…)\z` around it). The engine runs in linear time; there are no
  backreferences or look-arounds.
- Every `default` must be valid itself.
- A secret field needs `[network]` and the right `network`, like `[secret]`.
- All values together, as JSON, are at most 16 KiB.

## The values in the request

Every request carries the values of all fields that are not secret, by key: the defaults until
the user saves others.

```json
{"api":2,"call":"refresh","lang":"en",
 "settings":{"path":"/api/v1/alarms","min-count":1,"show-zero":false,"severity":"minor","hosts":[]}}
```

In Rust:

```rust
use patina_plugin_sdk::Request;

fn read(request: &Request) {
    let path = request.setting_text("path").unwrap_or("/api/v1/alarms");
    let min = request.setting_number("min-count").unwrap_or(1);
    let zero = request.setting_switch("show-zero").unwrap_or(false);
    let severity = request.setting_text("severity").unwrap_or("minor");
    let hosts: Vec<&str> = request.setting_list("hosts");
    let _ = (path, min, zero, severity, hosts);
}
```

Always have a fallback: an older Patina sends no `settings`, and `--check-plugin` sends the
defaults.

## What the user sees

- One control per field with your label and description: a text field, a number with − and +,
  a switch, a segmented control or a dropdown for a choice, chips for a multi-select (API 5), a
  text box with one entry per line for a list, and Set… / Change… / Remove for a secret. A value
  that differs from your default is marked with a dot.
- The cards of sections stand in two columns when the page is wide enough (from about 760
  pixels), one below the other otherwise.
- The head of the page shows the plugin's monogram, name, version and author, badges for its
  state, the servers it may reach and the rights that show things (sidebars, notifications,
  header element, header bar), and the buttons **Open sidebar** (when it has sidebars) and
  **Switch off** / **Switch on**. API 5 plugins can add a line at the foot of the page
  ([`settings_footer`](display.md#the-line-at-the-foot-of-the-settings-page-api-5)).
- Each field is checked while the user types; **Save** stays off until all are valid.
  **Reset to defaults** fills in your defaults.
- Values are saved in `~/.config/patina/plugin-settings/<plugin>.toml` (mode 600), outside the
  plugin's folder: an update keeps them, unless it is signed with another key or is unsigned
  where a signed version was installed; then the values start with the defaults. A saved value
  the new version does not accept falls back to the default, with a note on the page.
- Removing the plugin deletes its settings, unless the user unticks that.

## Changing fields in an update

- A new field starts with its default.
- A removed field's value is dropped at the next save.
- A changed rule (a shorter `max_length`, a new `pattern`) may make a saved value invalid: the
  user gets the default and a note. Prefer new keys over changed meanings.
- A plugin from a [repository](repository.md) whose update adds secret fields shows them in the
  update review ("New token fields: …"); changed fields add "Its settings fields changed; check
  them after installing."
