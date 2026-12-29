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
its output has been quiet for about five seconds, or for a second while its bottom rows show
a typical question ("Do you want to proceed?", "(y/n)", "[Y/n]", "❯ 1. Yes", "Allow …?",
"Press Enter to continue"). What you type yourself is not counted as its work.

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

Nothing is typed without your click, and only while the pane's shell is at its prompt. Host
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
- "Quiet" is a guess: an agent that thinks for a long time without printing anything counts
  as waiting.
