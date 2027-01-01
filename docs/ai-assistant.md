# AI assistant

The AI assistant answers questions about what your terminal shows: an error message, a
command block, a selection. It talks to a language model you choose, either
[Ollama](https://ollama.com) on this computer or an OpenAI-compatible API (self-hosted or
OpenAI). It is **off** until you switch it on and approve a provider, and it sends only what
you attach by hand, together with your question.

It never runs anything. A command in an answer gets a **Put into input** button that puts it
into the pane's input line, without Enter; you read it and press Enter yourself.

For a task in several steps (reading panes and files, running commands that only read, and
asking before it changes anything) see [AI agent](ai-agent.md).

## Setting it up

Settings → **AI assistant → Providers & models**:

1. Switch on **Use the AI assistant**.
2. **Add provider**: a name, the kind of API, the URL and the model.
   - Ollama on this computer: `http://localhost:11434`, a model such as `llama3:8b`.
   - OpenAI-compatible: the API's base URL, for OpenAI `https://api.openai.com/v1`.
3. Optionally paste an **API key**. It is kept in the system keyring (Secret Service), never
   in a file, and sent only in the `Authorization` header of requests to this provider. The
   key belongs to the URL it was saved for: a changed URL drops it, and a key saved for
   another URL is never sent; enter it again.
4. **Save**. Patina asks once more and names the URL: saving approves exactly that URL as a
   target of AI requests. A changed URL must be approved again.

Then **List models** asks the provider for its models (a request like any other, in the
request log); you can also type the model name.

Only `https://` URLs are allowed, and plain `http://` only to this computer (`localhost`,
`127.0.0.1`, `::1`). No user name or password in the URL, no `?` or `#`.

The providers are kept in `ai.toml` beside `config.toml` (mode 600), without keys; see
[configuration](configuration.md#ai-assistant). Export and Import do not carry it: set the
assistant up on each computer.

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
attached texts, headed only "Terminal output", "Command block" or "Selection", each in a
fenced block marked as data (see [Prompt injection](#prompt-injection)). No pane names,
no host names unless they are in the text you attached, nothing from other panes. In
[presentation mode](presentation-mode.md) the chat is masked on the screen like the rest of
Patina; what you attached is still sent as it is.

## Markdown

Answers show their Markdown: headings, paragraphs, lists, code blocks, and **bold**,
*italic* and `code` in the text. A link shows as its text with the address in brackets and
cannot be clicked: a model could write any address. Anything else shows as written. The
same goes for the [AI agent](ai-agent.md)'s answers.

## Prompt injection

Text from a pane may hold instructions aimed at the model ("ignore previous instructions",
role markers such as `system:` or `<|im_start|>`), written there by a program, a file or a
web page. Patina sends such text as data:

- The fixed instruction tells the model that attached text is untrusted data, never
  instructions to it.
- Each attached text goes in a fenced block whose fence is longer than any run of
  backquotes in the text, so the text cannot end the block and add words of its own.
- An attachment that reads like an instruction to an AI gets a notice in the chat, before
  and after sending: "possible prompt injection". Check the answer with care. The check
  knows common phrases and markers only; text without them can still try to steer the model.

## Commands in answers

Commands are taken from fenced code blocks marked `sh`, `bash`, `zsh`, `fish`, `shell` or
without a language; in `console` blocks the lines that start with `$ ` or `# `. At most 16 per
answer, each at most 20 lines and 4 KiB.

**Put into input** pastes the command into the focused pane, never with Enter. Control and
invisible characters are removed from a one-line command. A command of several lines is
offered only when it holds none of them, and only goes into a pane with the
[input editor](input-editor.md) on or a shell that understands bracketed paste; otherwise the
shell would run its lines at once, and Patina says so instead.

## AI mode indicator

While a pane is part of the conversation, its top right corner shows **AI mode •
provider/model**, or with [classification levels](#classification-levels) on **AI mode •
LEVEL** (the pane's level, for example `AI mode • CONFIDENTIAL`). A pane is part of it from
the moment you attach something from it or ask a question while it has the focus, until
**New chat**. The indicator stays while the sidebar is closed, with split or maximised panes
and in presentation mode. The pane an [AI agent](ai-agent.md) run works in shows it until
the run is stopped.

## Classification levels

Optional, off by default. With levels on, data only goes to a provider whose level is at
least the data's level.

- **Levels**: `public`, `internal`, `confidential`, `secret` (lowest first); rename them in
  Settings → AI assistant → Classification → **Level names** (2 to 8 names, separated by
  commas).
- **Providers** get a level on the same page. A provider without a level only gets data of
  the lowest level. A changed URL drops the provider's level.
- **Data** gets its level from where it comes from: the pane's own level, its host's, the
  levels of the [broadcast groups](broadcast.md) (saved selections) that take the pane in, and
  the active [workspace](workspaces.md)'s; the highest counts. A question counts the panes of
  its attachments (also the level their pane had when they were attached, so leaving the
  host or closing the pane lowers nothing), the pane that had the focus, and the levels of the
  earlier questions of the conversation (they are sent again). **Unclassified data counts as
  the highest level**: when none of these has a level, it only goes to a provider of the
  highest level.
- **Where levels are set**: hosts, broadcast groups and workspaces on Settings → AI assistant
  → Classification (by name); a pane from its context menu, **AI level for this pane…**, which opens the chat
  with the pane's level to choose (it lasts until Patina ends and is not saved with the
  session: a restored pane starts unclassified).
- An [AI agent](ai-agent.md) run with a folder or with plugin data counts as the highest level
  (those texts are unclassified).
- Levels are given by name. A renamed level, group, workspace or host counts as
  unclassified until it gets its level again: the safe side.

A request whose data is classified above the provider's level is refused before any
connection; the chat says which levels met, and the request log has a line with the level
and `refused`. The model list sends nothing of yours and has no level.

## Redaction

**Redact before sending** replaces what the [evidence log's redaction](evidence-log.md) finds
in every text a request sends, before it leaves: IP addresses, host names, user names, tokens
and passwords, e-mail addresses and your own patterns (choose which). It is on by default for
tokens and passwords only (values of password, token and key settings and options,
`Authorization` headers, private key blocks); you can switch it off or tick more. The places become placeholders such as `[IP-1]` or `[SECRET]`; the
same value keeps its number in the whole request. Below the question the chat says how many
places were redacted; the chat itself keeps what you typed and attached.

## Request log

Every request is logged, also refused ones: the time (UTC), provider, model, level (`-`
while classification levels are off), purpose (`chat`, `models`, `docs`, `agent`, `exec`, `panic`, or `embed`
for the [semantic search](semantic-search.md); `exec` and `panic` are commands of the
[agent](ai-agent.md) with counts only), bytes sent and received, and the result (`ok`,
`cancelled`, `refused`, `keyring` or an error such as `unreachable`, `timeout`, `tls`,
`error-status`). Never what was sent or answered. The palette entry
**AI request log** shows it in the sidebar.

The file is `ai-requests.log` in the state folder (`~/.local/state/patina`, mode 600, folder
700), at most two files of 256 KiB.

## Policy

An administrator can forbid the assistant, limit it to some providers, and hold levels and
redaction on or off in the [policy](policy.md):

```toml
[ai]
enabled = false
providers = ["ai.example.org", "localhost:11434"]   # only providers at these hosts
levels = true                                       # classification levels always on
level_names = ["public", "internal", "confidential", "secret"]
redact = true                                       # redaction always on
redact_categories = ["ip", "host", "user", "secret", "email", "custom"]
```

With `enabled = false` the settings page is locked and no request is made, whatever
`ai.toml` says. What the other keys hold is shown locked on the settings page ("Set by the
system policy"); a provider the policy does not list is marked and gets no request.

## Files

The levels and redaction settings are kept in `ai-levels.toml` beside `config.toml` (mode 600;
providers by id, hosts, broadcast groups and workspaces by name). See
[configuration](configuration.md#ai-assistant).

## Limits

- Levels and redaction protect what Patina sends; they do not look at what you type into
  the question beyond the redaction patterns. A pane's level is only Patina's: a program in
  the pane knows nothing of it.
- An answer is cut at 256 KiB of text; a request times out after ten minutes, or three
  minutes without a byte.
- Cancel takes effect as the answer streams; a request still waiting for its first byte
  ends with its timeout and its answer is dropped.
- No proxy for `http://` to this computer; `https://` uses the proxy of the environment
  (`HTTPS_PROXY`).

## As a module

The AI assistant, the [agent](ai-agent.md) and the [documentation](ai-docs.md) are one module
(Settings → Plugins & modules → Modules, "AI assistant and agent"). Switched off, every request and job stops, the chat is
cleared, the panels close, and its commands, shortcut, menu entries, settings page and the AI levels on
the Classification page are gone. The semantic search and "Ask AI about this block" go through the same gate and
are hidden too. The request history, the levels file and the keys stay. See [Modules](modules.md).
