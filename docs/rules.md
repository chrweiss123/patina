# Rules

A rule does one thing when something happens: "when a command in an ssh pane
prints `No space left on device`, put `df -h` into the command line". Rules
are made in Settings → **Rules** (a form, no TOML needed) and live in
`$XDG_CONFIG_HOME/patina/rules.toml` (mode 600). A rule has a name, a switch,
where it applies (all panes, local or ssh panes, host patterns such as
`*.example.org`, tab groups), one trigger and one action. Every matching rule
acts. A rule Patina cannot use is switched off with the reason; nothing breaks.

**Triggers**

- Output: text or a regular expression in a command block's output, checked
  when the block ends (the first 256 KiB; without the shell integration on
  estimated blocks). Optional: exit code and a command pattern.
- Command end: the exit code (`1`, `!=0`, `1-127`) and a command pattern
  (`make*`).
- Connection: an ssh pane to a matching host was opened, closed or failed.
- Channel: new data in a plugin channel (`plugin.channel`). A plugin gets
  such an event only for a channel it may read.

Regular expressions run without backtracking (no exponential cases); a search
stops after 25 ms and very large patterns are refused.

**Actions**

- Notice, mark (block, pane or tab), show the host note.
- Suggest a command or snippet: it goes into the command line, never with
  Enter. The snippet is found by its name (case does not matter) when the
  rule fires; its text follows the same rules as a command (one line, the
  placeholders below). A snippet that is gone or does not fit suggests
  nothing, and a notice says why; the dry run shows the same.
- Run a command after asking: the question shows the command, the pane, the
  host and LIVE for live hosts. Cancel is the default; Enter, Space and Tab
  never run it, only a click on Run or **Ctrl+Enter**. The live host warning
  still follows.
- Hand the event to a plugin with the right `rule.events`.

Only one rule command per prompt: once a rule put a command into a pane, no
other rule does until the next prompt.

**Placeholders.** The commands of "suggest" and "run" can use `{{host}}`,
`{{user}}`, `{{exit}}`, `{{match}}`, `{{g1}}` … `{{g9}}` and named regex
groups. Patina puts each value in as one single-quoted shell word, without
control characters, at most 256 characters, highlighted in the question. A
placeholder must stand as a plain word: not inside quotes, arithmetic
(`$(( ))`, `(( ))`, `$[ ]`), `[[ ]]`, `${ }` or array subscripts, not in the
arguments of `let`, `declare`, `read`, `unset` and the like, not after
`test -v`, `printf -v`, `wait -p` or `case`, not among the arguments of a
command that runs one as code, now or later (`trap`, `eval`, `source`, `.`,
`alias`, `bind`, `compgen`, `complete`, `emulate`, `fc`, `sched`, `zstyle`,
`watch`), not after the `-c` of a command that names a shell (`sh -c`,
`sudo bash -lc`, also `su -c`, `flock -c`, `script -c`), not in the value of
a variable the shell runs as code later (`PS0`, `PS1`, `PS2`, `PS4`,
`PROMPT_COMMAND`, `BASH_ENV`, `ENV`, zsh's `precmd_functions` and the other
hook arrays), and not after `$( )`, backticks or `${ }` inside double quotes;
such a rule is refused with the reason. A value with a
backslash or a single quote builds no command at all (fish reads those
differently), and neither does a value with a backtick, `$(` or `${` (zsh
evaluates numeric arguments such as those of `printf %d`, `shift` or `exit` as
arithmetic and runs a substitution in an array subscript there, quotes or not)
or one that starts with a dash (the command would take it as an option, quotes
or not): nothing is suggested or asked, a notice says why. The remote command
of ssh (`ssh host cmd {{g1}}`: the remote shell parses the string again, so
the quotes do not hold there), other programs that hand a string to a shell
(`tmux new-window`, `xargs`) and your own aliases and functions that wrap
such commands are up to you as the author of the rule.

**Automatic runs.** A rule runs its command without asking only if all of
these hold:

1. automatic runs are switched on (Settings → Rules, off by default; this
   computer only, an import switches them off),
2. the rule allows it ("May run without asking"),
3. the command stands word for word on the allow list, without placeholders,
4. the pane is not a live host, and
5. the command does not go to a broadcast.

This works in local and ssh panes. Otherwise the rule asks; for a rule that
may run without asking, the question says why it did not.

**Emergency stop.** While automatic runs are on, the header bar shows
"Automatic active". A click or **Ctrl+Shift+Z** pauses them ("Automatic
paused") and resumes them; the shortcut only applies while automatic runs are
on, otherwise the key goes to the program.

**Limits.** A cooldown per rule and pane (10 s by default, at least 30 s for
rules that may run without asking), at most 6 actions per rule and pane in 10
minutes, at most 3 automatic runs per rule and pane and 20 in all in 10
minutes (then automatic runs pause on their own). The output of a rule's own
command does not trigger that rule again.

**Rules page.** The list shows each rule with its switch, hits since start and
when it last acted; plugin rules have a pill with their origin. "Dry run"
tests a rule against a command block (the selected one in the focused pane,
else the newest) and shows the match, the placeholder values, the command and
whether it would ask or run, without doing anything. "Create rule from this
block" (block menu, palette "Command block: create rule") opens the form
filled in from a block and runs the dry run on it; nothing is saved before
"Save". The rule log (`$XDG_STATE_HOME/patina/rules.log`, mode 600, at most
2 × 256 KiB) records time, rule, pane, host, action and result, never output;
"Clear" empties it.

**Rules from plugins.** A plugin with the right `rule.suggest` can suggest up
to 8 rules. They show up on the Rules page under "Suggested by plugins"; you
accept (optionally after "Review…") or dismiss each one. An accepted rule
keeps the plugin as its origin and never runs without asking; only you can
allow that later. The system policy can forbid rules from plugins.

```toml
# rules.toml (written by Settings → Rules)
version = 1          # the file format, see Files and formats

[automatic]
enabled = false
allow = ["uptime"]

[[rule]]
name = "Disk full"
panes = "ssh"
trigger = "output"
pattern = "No space left on device"
action = "suggest"
command = "df -h"
```
