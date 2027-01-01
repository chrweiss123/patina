# Semantic search

The semantic search answers questions in plain words ("when was the disk full on the
database?", "how did I restart nginx?") over what Patina keeps of your work: the
[input history](input-editor.md), the [evidence logs](evidence-log.md) and the
[case files](case-file.md). It compares the meaning of your question with the meaning of
the pieces, so it also finds a `df -h` for "disk full".

The meaning comes from an embedding model of [Ollama](https://ollama.com) **on this
computer**. Nothing goes anywhere else. It is **off** until you switch it on.

## Setting it up

1. Install Ollama and pull an embedding model, for example `ollama pull nomic-embed-text`.
2. Settings → **AI assistant → Providers & models**: add Ollama on this computer as a provider
   (`http://localhost:11434`) and approve it, as for the [AI assistant](ai-assistant.md).
   The assistant's master switch must be on.
3. In the section **Semantic search** of the same page, switch on **Use the semantic
   search** and choose the **Embedding model** (`nomic-embed-text` by default; models with
   "embed" in their name that **List models** found are offered as buttons, any other can be
   set as `[search] model` in `config.toml`). With several Ollama servers on this computer,
   choose the one under **Embeddings from**.

Only an approved Ollama provider whose URL points to this computer (`localhost`,
`127.0.0.1`, `::1`) is used. The AI request gate refuses embeddings for any other provider,
even an approved one, so the texts of the index never leave this computer.

## Searching

"Semantic search…" in the [command palette](command-palette.md), or the search button in the
title of the AI assistant's panel, opens the panel in the sidebar. There is no shortcut.

- Opening the panel brings the index up to date (also the button with the clock in its
  title). Only pieces that are not in the index yet are sent to Ollama, 32 at a time; files
  that did not change are not read again. The panel shows the progress; **Cancel** stops,
  what is done so far is kept.
- Type a question and press Enter. The question is sent to Ollama the same way, then compared
  with every piece in the index. The 20 closest results are listed with their source, time
  (UTC) and first lines.
- Click a result to open it:
  - a command of the input history goes into the focused pane's input line, without Enter
    (a command of several lines only into the input editor or a shell with bracketed paste);
  - a piece of an evidence log opens the log in a new pane at its line (`less` or `$EDITOR`
    with `+<line>`, a temporary copy as with **Open** on the evidence log card);
  - an entry of a case file opens the case file card at that entry. Opening a case file that
    is not the open case makes it the open case, as **Open case…** does.

Every request is a line in the [AI request log](ai-assistant.md#request-log) (purpose
`embed`), never with its text.

## What is indexed

| Source | One piece is |
|--------|--------------|
| Input history | one command (per host); only while the history is kept on disk |
| Evidence log | one command with the first 40 lines of its output, or 40 lines of output without a command |
| Case file | one entry: its title (command, note) and its text |

A piece is cut at 1500 characters. Logs of the old "Record output" format are left out.
Command blocks that live only in the panes are not indexed; the commands you sent with the
input editor are, through its history.

## The index

The index is kept in `$XDG_STATE_HOME/patina/search/` (default `~/.local/state/patina/search/`,
folder mode 700, files mode 600, written atomically):

- `vectors.f32`: the vectors, 32-bit floats, little-endian;
- `index.jsonl`: one line per vector with a pointer to its piece (the host of the history and
  the command's time, the evidence log's file name and record, the case file's name and entry
  number), the piece's time and a 64-bit fingerprint of its text; the files as they were read;
  a checksum of the vectors.

The index holds **no text**. A result reads its piece from the source again; a piece that was
changed or deleted since is left out. The index keeps at most 20,000 pieces (fewer for very long
vectors: at most 64 MB of vectors); the newest are kept. One update reads at most 256 MB of
changed files; the rest follows in the next update. Choosing another model builds the index
again.

**Delete search index…** (palette, the panel, or the section on the settings page) asks first,
then deletes the index; the sources stay. Switching the search off keeps the index.

## Limits

- A result is as good as the embedding model: the search finds what is close in meaning, not
  exact words. For exact text use the evidence log card's search or the search in all panes
  (see [shortcuts](shortcuts.md)).
- The index is brought up to date when the panel opens or with its button, not in the
  background.
- Entries of the input history, logs and case files written after the last update are not
  found until the next one.
- With [classification levels](ai-assistant.md#classification-levels) on, the indexed texts
  have no level of their own and count as the highest: the Ollama provider needs the highest
  level, or nothing is indexed. Redaction, when on, applies to them too.

## Security notes

- Default off. Embeddings only go to an Ollama server on this computer, through the same
  checks as every AI request (system policy, master switch, approval of the URL).
- Vectors can give away something of the text they come from (a fingerprint can confirm a
  guessed command). That is why the index has the same protection as the evidence logs: a
  private folder and files of mode 600.
- In [presentation mode](presentation-mode.md) the panel's question, sources and snippets are
  masked like everything else.
