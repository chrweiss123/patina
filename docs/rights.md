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
card, the device card) and then grant once. A one-use answer is for the resource that was asked: a grant of one use without a resource answers only a question without a resource.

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
`data.channel.publish` (what a plugin needs for `events.publish`), `events.*`. Reading what a pane shows is a right of its
own (`pane.read`, `pane.selection`, `pane.host`): a plugin that can read a pane and also send,
reach the network or publish data is marked **powerful**.

## In the app

One service decides every right of the app. It holds the engine, reads the system policy and
keeps your answers.

**The question card.** When a right is at `ask` or `ask each time`, a card names who asks, the
right and the resource. You can answer **Once**, **This session**, **Always** or **Deny**; the
card offers only the scopes the engine allows (`ask each time` allows only once). Rules of the
card:

- One card per question, in the order they came. Nothing is answered for you.
- The Allow buttons wake a moment after the card appears and again when the window gets the
  focus, so a key press that was on its way cannot approve.
- A plugin can have at most 4 questions waiting, the whole queue at most 32; more are refused.
- A right the policy locks is not asked; it is refused.
- A card ends when the subject goes away (a removed or switched-off plugin).
- **Deny** on a question that asks each time grants nothing: the next use asks again. On a
  question that asks once per session it refuses for the session.

**Your answers.** They are in `rights.toml` in the config folder (`version = 1`, one
`[[grant]]` per answer with `who`, `right`, `resource`, `level` and `until`). The file is read
strictly: at most 256 KiB and 2000 entries. A right that no longer exists is dropped with a
notice, a duplicate keeps the stricter level, and a file that cannot be read is renamed to
`rights.toml.broken` and starts empty. An answer the policy forbids does not count. Writes are
atomic. **Settings → Security & privacy → Rights & log** lists the answers with **Revoke**, marks rights the policy locks
as "Set by the system policy", and shows the decision log (names only, never values).

**What the old settings became.** The five levels of the AI agent are the rights
`ai.agent.read` to `ai.agent.autonomous`: the level you choose is your standing answer, so
*Allow list* runs a command on the list without the dialog and *Autonomous* runs for its time.
Every command at *Run after approval* asks. The access level of a secret for scripts
(*Free*, *Confirm*, *Blocked*) is your standing answer for `secrets.read` on that secret; the
policy and the engine can close it, and the engine never makes a level more open. The approval
card of a script stays its own card and gives one use. Relay roles and device levels are
`Subject::Relay` roles (`admin`, `approver`, `member`; `own`, `trusted`, `guest`; `viewer`);
the relay's signed log still decides who is what, the policy can only take rights away.
