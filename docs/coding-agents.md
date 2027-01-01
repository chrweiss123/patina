# Coding agents

Patina recognises coding-agent CLIs you run in a pane (Claude Code `claude`, OpenAI
`codex`, `aider`, `gemini`, `opencode`, `goose`, `cursor-agent`, `qwen`). It does not talk to
them or change them: it only watches when they wait for you, and after a restart it offers
to resume them. This is about programs in your terminal, not Patina's own
[AI assistant](ai-assistant.md) or [AI agent](ai-agent.md).

Switch it off with **Settings → Terminal → Notifications → Watch coding agents**
(`[notifications] agents`, on by default).

## Waiting for input

An agent counts as running while its program is the foreground program of a local shell
(also when it is started through `node`, `bun` or `python`). It counts as **waiting** when
its bottom rows show a typical question and its output has been quiet for a second ("Do you
want to proceed?", "(y/n)", "[Y/n]", "❯ 1. Yes", "Allow …?", "Press Enter to continue",
"Waiting for user confirmation"). That is the main signal.

Silence alone counts only in addition, after a longer delay: **Also count silence as waiting
after** (`[notifications] agent_quiet_secs`, default 60 seconds, 10 to 3600; 0 or **Off**:
silence never counts). What you type yourself is not counted as its work.

When it starts to wait:

- its tab gets a small prompt mark while the tab is in the background (showing the tab
  clears it, like the marks of [finished commands](notifications.md));
- a notice appears in the window you work in when the pane is not on the screen; a click on
  it shows the pane;
- a desktop notification only when you switched those on (**Also as a desktop
  notification**), and only while nobody looks at the pane.

The texts name the program and the pane, never the agent's output. The output is only read
to decide on the mark.

## The list of running agents

Type "agent" in the [command palette](command-palette.md): every running agent has an entry
("Coding agent: claude · waiting for input") with its tab and pane and since when it is in
that state; waiting ones come first. Choosing one shows its pane wherever it is. In
[presentation mode](presentation-mode.md) the places are masked like elsewhere.

## Resuming after a restart

When the [session](session.md) is saved, a local pane remembers which agent ran in its
foreground (only its program name). When the pane comes back in the same folder, a bar
below it asks: "claude ran here before Patina closed. Resume it?"

- **Run claude --continue** types the resume command and presses Enter,
- **Insert** types it without Enter,
- **Not now** closes the bar.

Nothing is typed without your click, and only while the pane's shell is at its prompt with an
empty command line ("Clear the command line first." otherwise; the bar stays) and still in
the folder the agent ran in (after a `cd` the bar goes and nothing is typed). Host
(ssh) panes never get the offer, nor a pane whose folder is gone. The commands come from
Patina's own table:

| Program | Resume command |
|---|---|
| `claude` | `claude --continue` |
| `codex` | `codex resume --last` |
| `aider` | `aider --restore-chat-history` |
| `opencode` | `opencode --continue` |
| `goose` | `goose session --resume` |

`gemini`, `cursor-agent` and `qwen` are recognised but get no offer.

## Limits

- Agents inside an ssh session or tmux are not seen (only the local foreground program is).
- The question list is short on purpose. An agent that asks in other words is only seen
  through the silence delay; one that thinks longer than that without printing anything
  counts as waiting.

## As a module

Coding agent detection is a module (Settings → Plugins & modules → Modules, "Coding agents"). Switched off, no pane is
looked at, no tab is marked as waiting, the palette lists no agents and no resume offer shows;
the agents already seen are forgotten and the timer stops. The saved resume list stays. See
[Modules](modules.md).
