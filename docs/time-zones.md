# Time zones

Two small helps for working across time zones. Both work offline: zone names and their rules
come from the system's time zone database (`/usr/share/zoneinfo`, or `TZDIR`).

## Clocks in the performance meter

With the [performance meter](performance-meter.md) on, the title bar shows a UTC clock and a
second clock with local time (or the other way round: **Clock** picks which one comes
first). Each clock is a value of the meter like any other: switch it off or move it under
**Shown values**.

**More time zones** takes up to 8 zone names of the database, separated by commas, for
example `America/New_York, Asia/Tokyo`. Each one gets a clock with the zone's abbreviation
(`EST`, `JST`); the tooltip names the zone and its offset from UTC. A name that is not in the
database is not taken (the last valid list stays). In `config.toml` the clocks are items of
`[meter] items`: `"clock"`, `"clock_other"` and `"tz:<zone>"`.

The clocks show hours and minutes; the meter only redraws the title bar when a shown value
changes, so the clocks wake an idle window at most once a minute.

## Timestamps in the output

Point at a timestamp in the terminal and a pill at the bottom edge of the pane shows the
moment in UTC and in local time (with the local offset). Recognised are:

- ISO 8601 / RFC 3339: `2024-05-01T10:20:30Z`, `2024-05-01 10:20:30.123+02:00`, also with a
  space before an offset with minutes as `ls --full-time`, `stat` and git write it
  (`2024-05-01 10:20:30.123456789 +0200`)
- syslog: `May  1 10:20:30`
- web server logs (common log format): `10/Oct/2024:13:55:36 +0200`
- Unix time: 10 digits for seconds (also with a fraction, `1364481363.243`) or 13 digits for
  milliseconds, as a whole word and only between 2001 and 2100, so most other numbers are no
  timestamp.

A date alone or a time alone is no moment and shows nothing. A timestamp without a zone
(syslog, ISO without `Z` or offset) is taken as local time of this computer; the pill says
so ("No zone given: local time assumed"). Syslog has no year either: the current one is
taken, or the year before when that would put the time more than a day into the future (or
for February 29 of a year without one).
A Unix time is marked as such.

Only the row under the pointer is looked at, and only when the pointer moves to another
cell. Links win: over a link or (with Ctrl) a URL or host name, their pill shows instead. In
[presentation mode](presentation-mode.md) a timestamp inside masked text shows no pill.
Switch it off with **Settings, Terminal, Timestamps in UTC and local time**
(`[terminal] time_hover = false`).
