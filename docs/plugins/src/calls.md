# Calls and answers

Patina writes one JSON request into the module and reads one JSON answer. With the Rust SDK you
work with the types `Request` and `Response`; this page shows the JSON underneath, which is
what a plugin in another language reads and writes.

## The request

```json
{"api":2,"call":"command","command":"send-selection","lang":"en",
 "pane":{"live":false,"host":"web-1.example.org"},"screen":"…","selection":"ls -l",
 "settings":{"target":"next"}}
```

| Member | In which calls | What it is |
|---|---|---|
| `api` | all | the manifest's API version (1 to 4) |
| `call` | all | `command`, `hosts`, `snippets`, `status`, with API 2 `refresh`, `fetched`, `rule_event`, `rules`, with API 3 `start`, `timer`, `panel`, `file` |
| `lang` | all | the user's language: `en` or `de` |
| `command` | `command` (and its `fetched`) | the command's `id` |
| `pane`, `screen`, `selection` | `command`, with `screen.read` | the active pane: `live` and `host`; its visible text and selection (at most 64 KiB each) |
| `for`, `state`, `responses` | `fetched` | see [Network](network.md) |
| `channels` | API 2, all but `fetched` | the channels the plugin may read that hold data ([Data channels](channels.md)) |
| `rule_event` | `rule_event` | the event ([Rules](rules.md)) |
| `settings` | all, if the plugin has settings fields | the values ([Settings fields](settings.md)) |
| `git` | `command`, `status`, `refresh`, with `pane.git` | the Git repository of the focused local pane: `branch`, `upstream`, `remote` with `host` and `path` ([Rights](rights.md#panegit)) |
| `now_ms`, `tz` | API 3, all | the time (UTC, ms since 1970) and the local time zone ([Timers and the clock](timers.md#the-clock)) |
| `timer` | API 3, `timer` | the timer's name |
| `panel`, `event` | API 3, `panel` (`panel` also in its `fetched`) | the sidebar's id and what the user did ([Sidebars](panels.md#the-call)) |
| `file` | API 3, `file` | the outcome of a dialog ([Files](files.md#the-file-call)) |

Members that do not apply are left out. A request is at most 256 KiB (API 3: a `fetched` request
holds responses of up to 64 MiB each): when it would be larger,
Patina leaves out the largest channels first, then cuts the longer of screen and selection in
half until it fits. Settings are never left out.

**Ignore what you do not know.** Newer versions of Patina may add members and calls. The SDK
ignores unknown members and maps an unknown call to `Call::Other`; answer those with an empty
answer `{}`.

## The calls

| Call | When | Typical answer |
|---|---|---|
| `command` | the user runs one of the plugin's commands (right `palette`) | `actions` (send, status), `fetch`, or `error` |
| `status` | every `status_interval` seconds (right `status`) | a `status` action, `publish`, `fetch`, or `{}` |
| `refresh` | every `refresh_interval` seconds (API 2) | `fetch` or `publish` |
| `fetched` | the responses to the requests of the previous answer (API 2) | like the answer to the call it follows (`for`) |
| `hosts` | when Patina loads its host sources (right `hosts`) | `hosts` |
| `snippets` | once after loading (right `snippets`) | `snippets` |
| `rules` | once after loading, and when the right is switched on (right `rule.suggest`) | `rules` |
| `rule_event` | a rule of the user hands its event to the plugin (right `rule.events`) | a `status` action or `{}` |
| `start` | API 3: once after loading | `timers` |
| `timer` | API 3: a tick of one of its timers | `fetch`, `publish`, a `header` action, `{}` |
| `panel` | API 3: a sidebar is opened or used (right `panel`) | `panel` (a tree), sidebar `actions`, `fetch` |
| `file` | API 3: the outcome of a save or open dialog | like the answer to a command |
| `enrich` | API 6: the user asks about the values ticked in the IOC card (right `ioc.enrich`) | `enrich`, `fetch` ([IOC lookups](extensions.md#api-6-ioc-lookups)) |

## The answer

Each member is optional; unknown members are ignored.

```json
{"hosts":[{"name":"web-1.example.org","user":"ops","connect":"ssh"}]}
{"snippets":[{"name":"Uptime","description":"…","text":"uptime","hosts":["web-1.example.org"]}]}
{"actions":[{"send":{"to":"next","text":"ls -l"}},{"status":{"text":"Done","secs":5}}]}
{"actions":[{"publish":{"channel":"alarms","data":{"count":2}}}]}
{"fetch":[{"id":"alarms","method":"GET","url":"https://alarms.example.com/api"}],"state":"page 1"}
{"rules":[{"id":"disk-full","name":"Disk full","trigger":"output","pattern":"No space left","action":"notice","message":"Disk full"}]}
{"error":"what went wrong"}
{}
```

| Member | What it does |
|---|---|
| `hosts` | hosts for quick connect (answer to `hosts`, at most 1000) |
| `snippets` | snippets (answer to `snippets`, at most 50) |
| `rules` | suggested rules (answer to `rules`, at most 8) |
| `actions` | at most 4 (API 3: 64): `send` (only in answer to a command), `status`, `publish` (never in answer to a command); API 3 adds `notice`, `header`, `notify` |
| `fetch`, `state` | requests for Patina to make (API 2); an answer with `fetch` holds nothing else but `state` |
| `error` | one line shown to the user as the plugin's error (API 3: as a notice with the level `error`) |
| `timers` | API 3: start, change or stop timers ([Timers](timers.md)) |
| `file` | API 3: a save or open dialog ([Files](files.md)) |

## API 3

API 3 keeps everything above and adds four calls, a few request members and new answer members.
Which call may do what:

| Call | `send` | `publish` | `notice`, `header`, `notify` | `timers` | `fetch` | `file` |
|---|---|---|---|---|---|---|
| `command` (and its `fetched`) | yes | no | yes | yes | yes | yes |
| `status`, `refresh` | no | yes | yes | yes | yes | no |
| `start`, `timer` (and their `fetched`) | no | yes | yes | yes | yes | no |
| `rule_event` | no | no | yes | yes | no | no |
| `file` | yes | no | yes | yes | yes | yes |
| `panel` (and its `fetched`) | no: sidebar actions (below) | no | yes | yes | yes | after an event the user started |
| `hosts` | – | – | – | no | – | – |

- `notice` needs no right, `header` the right `status`, `notify` the right `notify`.
- `timers` cannot stand in an answer with `fetch`: put them into the answer that ends the
  exchange.
- The answer to a `panel` call has a format of its own: `panel` (the tree of elements) and up to
  8 `actions`: those of the sidebar (`open_host`, `input`, `command`, `open_panel`; each only
  after something the user did) and `notice`, `header`, `notify` as in other answers. It may hold `timers` too. See [Sidebars](panels.md#actions).
- A file dialog comes only after something the user did: a command, or a sidebar event the user
  started (opening it, a button, a row action, submitting a form). See [Files](files.md#rules).
- Hosts in the answer to `hosts` may carry `subtitle`, `severity` and `badge`
  ([Host extras](host-extras.md)).
- An answer is at most 16 MiB (API 1 and 2: 256 KiB).

A plugin of API 1 or 2 never gets these calls and members, and an answer of such a plugin with
an API 3 action is refused as before.

## What counts as a failure

| Answer | Result |
|---|---|
| `{"error": "…"}` | the user sees the message (for a command); **not** a failure |
| an unknown action, a `send` outside a command, a `publish` in answer to a command, invalid JSON, too large | refused as a whole; counts as a failure |
| a trap (panic), out of fuel or memory, over its time | a failure |
| an action without its right | refused and logged; not a failure |
| a host or snippet that breaks the rules | left out |

Three failures in a row suspend the plugin until the user switches it on again. A good answer
resets the count.

## In Rust

```rust
use patina_plugin_sdk::{Call, Request, Response};

pub fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Command("my-command") => Response::status("Done", 5),
        Call::Status => Response::empty(),
        Call::Other => Response::empty(), // a call of a newer Patina
        _ => Response::empty(),
    }
}

patina_plugin_sdk::patina_plugin!(handle);
```

The SDK reads the request, catches requests it cannot read and answers that are too large, and
writes the answer. See the [API reference](api-reference.md).
