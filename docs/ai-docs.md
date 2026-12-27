# Documentation from command blocks

Patina can write documentation from what you did in a pane: you tick the
[command blocks](command-blocks.md) that matter, and the [AI assistant](ai-assistant.md) turns
them into a **runbook** (one Patina runs step by step, see [runbooks](runbooks.md)) or a
**wiki article** in Markdown for BookStack or Confluence. You read and edit the result, then
save it, copy it, or upload it to a BookStack wiki.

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
  (`~/` is your home folder).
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

Confluence has no upload: its API wants its own storage format, not Markdown. Copy the text
or save it and paste or import it in Confluence.

## Limits and security notes

- Up to 50 blocks are listed; each output is sent cut at 8 KiB, the whole request at most
  512 KiB.
- What you tick is sent as it is, also in [presentation mode](presentation-mode.md) (the
  card is masked on the screen). Check **Show what is sent** for passwords and tokens before
  you send; the AI is told not to write any into the document, but read the result.
- A runbook from the AI is a suggestion: Patina still asks before each step runs.
- No page is uploaded, no file written over, and no wiki address approved without a click on
  the question that names it.
