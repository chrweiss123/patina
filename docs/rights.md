# Rights of 3.0

One engine decides everything a plugin, a Lua script, the AI, a script on the local socket or a
remote party may do. It lives in the crate `patina-rights`. The system policy
(`/etc/patina/policy.toml`) feeds the same engine.

## A request

`subject` asks for `right` (and perhaps a `resource`), and the answer is **Allow**, **Deny** with a
reason, or **Ask** with a prompt.

- **Subject**: the user, a plugin, a Lua script, the AI, a script, a remote party (a relay role such
  as `admin`, a device level such as `guest`).
- **Right**: a dotted id, `net.fetch`, `pane.read`, `dock.sidebar`, `secrets.read`, `ai.agent.confirm`.
  The list is the catalogue; each right has a title and help text (Fluent) and a flag
  `powerful`. A right that is not in the catalogue is refused.
- **Resource**: what the right is used on: a host and port, a secret's name, a folder, a command.

## Levels

`Allow`, `Ask`, `AskEach`, `Deny`, from open to strict. The stricter one wins wherever two meet.
`Ask` lets the user answer once, for the session or for good. `AskEach` asks at every use.

Every right has a default level for each kind of subject. A plugin starts at `Ask` for most rights
and may do nothing without an answer for what reads or sends. The user starts at `Allow`.

## Who decides

1. **Policy** is a wall. `deny` refuses a right for everybody. `only` lists the resources a right
   may be used on (an empty list: none); `never` lists resources it is never used on. A **ceiling**
   is the most open level a right may have. A **lock** means the user's answers for that right do
   not count.
2. **Grants** are the user's answers and settings: for one subject or a whole kind, for one
   resource or any, `once`, for the `session` or `always`. A grant replaces the default. A policy
   rule is stricter than any grant.
3. **Defaults** of the catalogue.

A subject that cannot be asked (a script, a remote party) gets `Deny` where the answer would be
`Ask`. The reason says which level it was, so that the app can show its own approval (the secrets
card, the device card) and then grant once.

## Patterns

A policy names rights with patterns: an exact id (`net.fetch`), everything below a word
(`dock.*`; not `dock` itself), or `*`. Where a ceiling is picked, the more specific pattern wins:
exact id, then the longer prefix, then the shorter, then `*`. Of equal patterns the stricter wins.
`deny`, `only`, `never` and `lock` have no exceptions: any match counts.

Resource entries are exact (ASCII case ignored) or `*.example.com` (any name below it, not
`example.com` itself). Write the port into the entry when the request has one.

## The log

Every `check` is logged: time, subject, right, outcome. The log is a ring of 2000 lines. It holds
names, never values: a resource only for rights whose resource is a name, the reason of the
request and the text of commands never.

## Rights of the dock points

Each of the 12 dock points of the [architecture](architecture-3.md) has a right: `dock.sidebar`,
`dock.pane`, `dock.pane.header`, `dock.pane.footer`, `dock.mark`, `dock.hover`, `dock.menu`,
`dock.command`, `dock.topbar`, `dock.statusbar`, `dock.settings`, and the data and event rights
`data.channel.publish`, `data.channel.read`, `events.*`. Reading what a pane shows is a right of its
own (`pane.read`, `pane.selection`, `pane.host`): a plugin that can read a pane and also send,
reach the network or publish data is marked **powerful**.
