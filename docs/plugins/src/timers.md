# Timers and the clock

From API 3 on (`api = 3` in the manifest, Patina 2.0) a plugin sets its own
intervals: it starts named timers, and Patina calls it at each tick with the timer's name. Every
request also carries the current time and the user's time zone. Neither needs a right: a timer
only calls the plugin itself, and a call can do nothing more than the rights the user granted
allow.

## Starting timers

An API 3 plugin gets a `start` call once it is loaded (at Patina's start, after an install, an
update or when it is switched on). Its answer, like the answer to any other call, may start,
change or stop timers:

```json
{"timers":[{"name":"poll","every_secs":30},{"name":"cleanup","every_secs":3600}]}
```

In Rust: `Response::empty().timer("poll", 30).timer("cleanup", 3600)` (the `timer` helper adds to
any answer, so `Response::status("2 open", 30).timer("poll", 60)` works too).

- `name`: like a plugin name (`a-z`, `0-9`, `-`, at most 40 characters), once per answer.
- `every_secs`: the interval in seconds. `0` stops the timer.
- The same interval again keeps the timer's schedule; another interval starts it anew, with the
  first tick `every_secs` from now.
- At most 32 timers at a time.
- `timers` may stand in the answer to every call except `hosts` (a sidebar's `panel` call
  included), and except an answer that asks for requests (`fetch`): put it into the answer that
  ends the exchange.

## The tick

Each tick is a call of its own:

```json
{"api":3,"call":"timer","timer":"poll","lang":"en","now_ms":1767225600000,"tz":{…}, …}
```

In Rust: `Call::Timer(name)` (and `Call::Start` for the start call). A timer call is a
background call like `refresh`: its answer may ask for requests (`fetch`; the `fetched` call
says `"for": "timer"`, so keep the timer's name in `state` if you need it), publish to the
plugin's channels, show a status hint, a [notice or the header element](display.md) and send a
desktop notification (with `notify`), but it never types anything into a pane and never opens a
file dialog. API 5: `{"refresh_panel": {"id": "alarms"}}` reads one of its sidebars again where it
is open (a [`refresh` event](panels.md#the-call)). It carries
the channels and the settings fields as every request does.

Patina calls a plugin for one timer at a time: a tick that comes while the plugin still works on
another one goes next. Timers live in memory only and end when the plugin stops (switched off,
suspended after repeated errors, removed, or Patina quits); the next `start` call sets them up
again.

## The shortest interval

The manifest names the shortest interval its timers may have:

```toml
api = 3
timer_min_interval = 10   # seconds; 1 when left out
```

An answer that asks for a shorter interval (or for more than 32 timers, or a name twice) is
refused whole, as every answer that breaks the rules, and counts as an error of the plugin
(repeated errors suspend it). The technical floor is one second, the tick of Patina's plugin
clock; the longest interval is a year.

## The clock

Every request of an API 3 plugin carries:

| Field | Meaning |
|---|---|
| `now_ms` | The current time, UTC, in milliseconds since 1970. |
| `tz.name` | The IANA name of the local time zone (`Europe/Berlin`), when Patina knows it (from `TZ` or `/etc/localtime`). |
| `tz.offset_secs` | Seconds east of UTC at the time of the request (3600 in winter, 7200 in summer in Berlin). |

In Rust: `request.now_ms` and `request.tz`. A plugin has no clock of its own in the sandbox;
use these to stamp data, to decide whether something is stale or to show local times.

## Instead of `refresh` and a channel

With API 2 a plugin that wanted to keep working in the background had a fixed `refresh_interval`
and, to remember anything between calls, could only publish into its own channel and read it back
in the next request. With API 3 the timer calls the plugin directly, at the interval it chose, and
it keeps what it needs in its key-value store ([Storage](storage.md)). `refresh_interval`
still works for API 3 plugins, unchanged.

## Limits

| What | Limit |
|---|---|
| Timers per plugin | 32 |
| Interval | 1 second (or `timer_min_interval`) to one year |
| Timer calls at a time | 1 per plugin |

The SDK has them as `MAX_TIMERS`, `MIN_TIMER_SECS` and `MAX_TIMER_SECS`.
