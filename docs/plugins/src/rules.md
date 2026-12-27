# Rules

Patina's rules (Settings → Rules) react to output, the end of a command, an ssh connection or new
channel data: they show a notice, mark a block, suggest or run a command. Plugins take part in
two ways (API 2):

- `rule.events`: a rule hands its event to the plugin,
- `rule.suggest`: the plugin suggests rules; the user accepts each one.

## Getting rule events: `rule.events`

The user makes a rule whose action is "hand the event to a plugin" and picks yours. When the
rule fires, the plugin gets a `rule_event` call:

```json
{"api":2,"call":"rule_event","lang":"en",
 "rule_event":{"rule":"Disk full","trigger":"output","host":"web-1","live":false,
               "exit":1,"command":"df -h","values":{"match":"100%","g1":"/var"}}}
```

| Member | What it is |
|---|---|
| `rule` | the rule's name |
| `trigger` | `output`, `command_end`, `connection` or `channel` |
| `event` | for `connection`: `opened`, `closed` or `failed` |
| `host`, `live`, `exit` | the pane's host, whether it is live, the exit code |
| `command`, `values` | the command line and the pattern's values (`match`, `g1`, named groups); **only with `screen.read`** |
| `channel`, `data` | for a channel rule: the channel and its data, only for a channel the plugin may read (otherwise the call is not made) |

The answer may only show a `status` hint (API 3 also a notice, the header element, a desktop
notification and timers); `send`, `publish` and `fetch` are refused. A plugin gets one event at
a time and at most 10 a minute. `rule.events` is a sensitive right: ticked in the install review
like every right the manifest asks for, but off after an update from another publisher.

```rust
use patina_plugin_sdk::{Call, Request, Response};

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::RuleEvent(event) => Response::status(&format!("Rule {} fired", event.rule), 10),
        _ => Response::empty(),
    }
}
```

## Suggesting rules: `rule.suggest`

A plugin with `rule.suggest` gets the `rules` call once after loading (and when the right is
switched on). It answers with up to 8 rules in the keys of Patina's `rules.toml`:

```json
{"rules":[{"id":"disk-full",
  "name":"Disk full: suggest df -h", "name_de":"Platte voll: df -h vorschlagen",
  "description":"When a command reports a full disk, put df -h into the input line.",
  "trigger":"output", "pattern":"No space left on device",
  "panes":"ssh", "hosts":["*.example.org"],
  "action":"suggest", "command":"df -h"}]}
```

With the SDK:

```rust
use patina_plugin_sdk::{Response, RuleSuggestion};

fn rules() -> Response {
    Response::rules(vec![RuleSuggestion::on_output(
        "disk-full",
        "Disk full: suggest df -h",
        "No space left on device",
    )
    .description("When a command reports a full disk, put df -h into the input line.")
    .panes("ssh")
    .hosts(&["*.example.org"])
    .suggest("df -h")])
}
```

### The keys

- `id`: unique for the plugin, `[a-z0-9][a-z0-9-]{0,39}`.
- `name` (at most 60 characters) and `description` (one line); `name_de`, `description_de`
  optional.
- `trigger`:
  - `output`: `pattern`, `regex`, `ignore_case`, `exit`, `command_match`,
  - `command_end`: `exit` (`N`, `!=N` or `N-M`), `command_match`,
  - `connection`: `event` (`opened`, `closed`, `failed`),
  - `channel`: `channel` (one of the plugin's own channels or an approved one from `reads`),
    `pattern`.
- Scope, optional: `panes` (`all`, `local`, `ssh`), `hosts`, `groups`.
- `action`:
  - `notice` (`message`),
  - `mark` (`mark`: `block`, `pane`, `tab`),
  - `host_note`,
  - `suggest` (`command` or `snippet`): put into the input line, never sent,
  - `run` (`command`): runs after the user approves it,
  - `plugin`: calls the suggesting plugin itself (it needs `rule.events`).

There is no key for `enabled`, `automatic`, `cooldown`, `origin` or `plugin`. An unknown key, or a
rule Patina would not accept, drops that suggestion.

### Placeholders

A `command` may use placeholders such as `{{host}}` or `{{g1}}`. They must stand outside quotes,
arithmetic, `[[ ]]`, `${ }` and the arguments of `let`, `declare`, `read` and the like. Patina
quotes each value as one shell word; a value with a backslash or a single quote, or one that starts
with a dash (it would be an option of the command), is not put into a command at all.

### What the user sees

The suggestions show up in Settings → Rules, where the user accepts (optionally after editing)
or dismisses each one; a notice tells about new ones. An accepted rule keeps the plugin as its
origin. A suggested rule never runs without asking. The system policy can turn rules from
plugins off.

Suggest rules that help with what your plugin knows (its hosts, its channel), and keep their
names and descriptions clear: the user decides on them one by one.
