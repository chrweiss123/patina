# Documentation from command blocks

Patina can write documentation from what you did in a pane: you tick the
[command blocks](command-blocks.md) that matter, and the [AI assistant](ai-assistant.md) turns
them into a **runbook** (one Patina runs step by step, see [runbooks](runbooks.md)) or a
**wiki article** in Markdown for BookStack or Confluence. You read and edit the result, then
save it (as Markdown or in Confluence's storage format), copy it, or upload it to a BookStack
wiki or to Confluence.

It needs the AI assistant switched on with an approved provider, and command blocks, which
need the [shell integration](command-blocks.md#shell-integration).

## Opening it

- The block menu: **Create documentation from blocks…** (the block is ticked).
- The command palette: **Create documentation from blocks…** (the focused pane's selected or
  newest block is ticked).
- The AI assistant's sidebar: the pencil button at the top.

## Choosing what is sent

The card lists the newest 50 finished blocks of the pane, oldest first, each with its
command, exit code and size. Tick the ones that belong in the document; **Select all** and
**Select none** help. Choose **Runbook** or **Wiki article** and, if you like, a title.

The line under the list says how many blocks are ticked and how large the text is.
**Show what is sent** shows exactly that text. Each block goes as its command, its exit code
and its output, cut at 8 KiB; nothing else of the pane, no pane or host names unless they are
in a ticked block. Besides it, only fixed instructions for the AI are sent.

**Write with AI** sends it through the same approval as every AI request and logs it in the
[request log](ai-assistant.md#request-log) with the purpose `docs` (sizes only). The answer
streams in; **Cancel** stops it.

## The result

The answer opens in an editor; change what you like.

- **Runbook**: Patina checks the text as it would read the runbook. While a step would be
  left out (a code block not closed, a step too long or holding hidden characters, no steps at
  all), the card shows why and **Save as runbook** stays off. Fix the text and the check runs
  again. If the AI wrapped the whole answer in one code block, that wrapper is taken off.
- **Save as runbook** saves into the runbooks folder (`~/.config/patina/runbooks/`) under the
  name you give (the title by default); it appears in the Runbooks sidebar.
- **Save as file** saves anywhere: type a full path ending in `.md` or `.markdown`
  (`~/` is your home folder). A path ending in `.xhtml` gets the text converted to
  [Confluence's storage format](#confluence) instead; no network is used.
- **Copy** puts the text on the clipboard.

Files are new files with mode 600. If the file exists, Patina asks before it writes over it;
a link is never written through, and the folder of the file keeps its mode.

## Uploading to a wiki (BookStack)

Off until you set it up. **Set up wiki upload…** in the result asks for:

- the address of the BookStack wiki (`https://wiki.example.org`),
- the id of the book the pages go to,
- an API token of your BookStack user: its id and its secret (BookStack: your profile →
  API Tokens). The user needs the permission to use the API and to create pages in the book.

**Save** asks once more and names the address: saving approves exactly that address as the
target of uploads. A changed address must be approved again. The address must be `https://`
(plain `http://` only to this computer). The address and book are kept in `wiki.toml` beside
`config.toml` (mode 600); the token only in the system keyring, never in a file or a log.
Leave the token fields empty to keep the saved token. The token belongs to the address it
was saved for: saving another address drops it, and a token saved for another address (or by
Patina before 2.0.0-alpha.4) is never sent; enter it again. **Remove wiki upload** removes the
file and the token.

**Upload to wiki…** asks before every upload and names the wiki and the page title (the
document's first heading). The page is created with `POST /api/pages` in the chosen book; the
card shows its address afterwards.

## Confluence

Confluence keeps pages in its own XHTML, the storage format. Patina converts the Markdown for
it when you save an `.xhtml` file or upload to Confluence:

- headings, paragraphs, line breaks, block quotes, horizontal lines, bullet and numbered lists
  (also nested), tables (the first row is the header), bold, italic, inline code and links;
- code blocks become Confluence's **code** macro, with the language of the block when the
  macro knows it (`bash`, `sh`, `python`, `sql`, `yaml`, `json`, …; others show as plain text).

Links only go to `http`, `https` and `mailto` addresses; other links keep just their text.
HTML in the text is not passed on but shown as typed, and images become a link with their alt
text. What else Markdown has (footnotes, task lists, HTML blocks) stays plain text.

**Uploading** is off until you set it up with **Set up Confluence upload…** in the result:

- the address of the site, for Confluence Cloud with `/wiki`
  (`https://example.atlassian.net/wiki`), for Data Center with its context path, if any
  (`https://confluence.example.org`),
- the key of the space the pages go to (`OPS`; a personal space starts with `~`),
- optionally the id of the page the new pages go under (in Confluence: the page's **⋯** menu →
  **Page information**; the number in the address),
- the credential: for **Cloud** the e-mail address of your Atlassian account and an API token
  (id.atlassian.com → Security → API tokens), for **Data Center** leave the e-mail empty and
  use a personal access token (your profile → Personal Access Tokens). The user needs the
  permission to add pages in the space.

The rules are the same as for BookStack: **Save** asks once more and names the address, which
approves exactly that address; it must be `https://` (plain `http://` only to this computer),
and no redirect is followed. The address, space and parent page are kept in `confluence.toml`
beside `config.toml` (mode 600); the token only in the system keyring, bound to the address
(another address drops it; leave the token empty to keep the saved one). Cloud gets the e-mail
and token as HTTP Basic, Data Center the token as Bearer. **Remove Confluence upload** removes
the file and the token.

**Upload to Confluence…** asks before every upload and names the site, the space and the page
title (the document's first heading). The page is created with `POST /rest/api/content`; the
card shows its address afterwards.

## Limits and security notes

- Up to 50 blocks are listed; each output is sent cut at 8 KiB, the whole request at most
  512 KiB.
- What you tick is sent as it is, also in [presentation mode](presentation-mode.md) (the
  card is masked on the screen). Check **Show what is sent** for passwords and tokens before
  you send; the AI is told not to write any into the document, but read the result.
- A runbook from the AI is a suggestion: Patina still asks before each step runs.
- No page is uploaded, no file written over, and no wiki or Confluence address approved
  without a click on the question that names it.
- Confluence Cloud may retire the REST API version 1 Patina uses for creating pages; Data
  Center keeps it.
