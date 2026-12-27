# AI assistant

The AI assistant answers questions about what your terminal shows: an error message, a
command block, a selection. It talks to a language model you choose, either
[Ollama](https://ollama.com) on this computer or an OpenAI-compatible API (self-hosted or
OpenAI). It is **off** until you switch it on and approve a provider, and it sends only what
you attach by hand, together with your question.

It never runs anything. A command in an answer gets a **Put into input** button that puts it
into the pane's input line, without Enter; you read it and press Enter yourself.

For a task in several steps (reading a folder's files, proposing read-only commands you
approve one by one) see [AI agent](ai-agent.md).

## Setting it up

Settings → **AI assistant**:

1. Switch on **Use the AI assistant**.
2. **Add provider**: a name, the kind of API, the URL and the model.
   - Ollama on this computer: `http://localhost:11434`, a model such as `llama3:8b`.
   - OpenAI-compatible: the API's base URL, for OpenAI `https://api.openai.com/v1`.
3. Optionally paste an **API key**. It is kept in the system keyring (Secret Service, as
   plugin tokens are), never in a file, and sent only in the `Authorization` header of
   requests to this provider.
4. **Save**. Patina asks once more and names the URL: saving approves exactly that URL as a
   target of AI requests. A changed URL must be approved again.

Then **List models** asks the provider for its models (a request like any other: through
the approval and into the request log); you can also type the model name.

Only `https://` URLs are allowed, and plain `http://` only to this computer (`localhost`,
`127.0.0.1`, `::1`). No user name or password in the URL, no `?` or `#`.

The providers are kept in `ai.toml` beside `config.toml` (file mode 600, folder 700), without
keys. Export and Import do not carry it: set the assistant up on each computer.

## Asking

**Ctrl+Shift+Alt+A** (or "Show or hide the AI assistant" in the command palette) opens the
chat in the sidebar; the same again closes it. Escape gives the keyboard back to the
terminal.

- **+ Output** attaches the last 100 lines of the focused pane, **+ Block** its last finished
  [command block](command-blocks.md), **+ Selection** what is selected in it.
- The block menu has **Ask AI about this block**, the context menu **Ask AI about the
  selection** (with a selection), the palette "Command block: ask AI".
- Each attachment is shown above the question before anything is sent; × removes it. At most
  eight at a time, each cut at 32 KiB (the chat says so).
- Enter sends. The answer streams in; **Cancel** stops it, what came so far stays.
- **New chat** forgets the conversation. With several providers, choose one at the top.
- The pencil button writes a runbook or wiki article from command blocks you tick: see
  [Documentation from command blocks](ai-docs.md).

What is sent: a short fixed instruction, the conversation so far, your question and the
attached texts, headed only "Terminal output", "Command block" or "Selection". No pane names,
no host names unless they are in the text you attached, nothing from other panes. In
[presentation mode](presentation-mode.md) the chat is masked on the screen like the rest of
Patina; what you attached is still sent as it is.

## Commands in answers

Commands are taken from fenced code blocks marked `sh`, `bash`, `zsh`, `fish`, `shell` or
without a language; in `console` blocks the lines that start with `$ ` or `# `. At most 16 per
answer, each at most 20 lines and 4 KiB.

**Put into input** pastes the command into the focused pane, never with Enter. A one-line command loses control and invisible characters. A command of several lines
is offered only when it holds none of them, and only goes into a pane with the
[input editor](input-editor.md) on or a shell that understands bracketed paste; otherwise the
shell would run its lines at once, and Patina says so instead.

## AI mode indicator

While a pane is part of the conversation, its top right corner shows **AI mode •
provider/model**. A pane is part of it from the moment you attach something from it or ask a
question while it has the focus, until **New chat**. Closing the sidebar keeps the
conversation and the indicator. The pane an [AI agent](ai-agent.md) run works in shows it
too, until the run is stopped.

## Request log

Every request is logged, also refused ones: the time (UTC), provider, model, level (`-`
for now), purpose (`chat`, `models`, `docs` or `agent`), bytes sent and received, and the result (`ok`,
`cancelled`, `refused`, `keyring` or an error such as `unreachable`, `timeout`, `tls`,
`error-status`). Never what was sent or answered. The palette entry
**AI request log** shows it in the sidebar.

The file is `ai-requests.log` in the state folder (`~/.local/state/patina`, mode 600, folder
700), at most two files of 256 KiB.

## Policy

An administrator can forbid the assistant in the [policy](policy.md):

```toml
[ai]
enabled = false
```

Then the settings page is locked and no request is made, whatever `ai.toml` says.

## Limits

- An answer is cut at 256 KiB of text; a request times out after ten minutes, or three
  minutes without a byte.
- Cancel takes effect as the answer streams; a request still waiting for its first byte
  ends with its timeout and its answer is dropped.
- No proxy for `http://` to this computer; `https://` uses the proxy of the environment
  (`HTTPS_PROXY`).
