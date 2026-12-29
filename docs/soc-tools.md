# SOC tools

Small helpers for looking at suspicious output: decode what you selected and pull
indicators of compromise (IOCs) out of a pane. Both work locally; nothing leaves the
machine unless you ask a plugin about IOCs yourself.

## Decoders

Select text in a pane, then choose **Decode selection** in the pane's context menu (or in
the [command palette](command-palette.md)). The card shows the selection and a row of
decoders:

| Decoder              | Reads                                                         |
|----------------------|---------------------------------------------------------------|
| Base64               | standard alphabet, with or without `=` padding                |
| Base64 (URL-safe)    | `-` and `_` in place of `+` and `/`, with or without padding  |
| Hex                  | hex digits, also with `0x` and `:` or blanks between bytes    |
| URL encoding         | `%41` (a `+` stays as it is)                                  |
| Gzip, Zlib, Deflate  | compressed data (usually after Base64)                        |
| JWT                  | the header and payload of a JSON Web Token                    |
| Quoted-printable     | `=41`, soft line breaks                                       |
| HTML entities        | `&amp;`, `&#65;`, `&#x41;` and the common named ones          |
| ROT13                | letters turned by 13                                          |
| Unicode escapes      | `\x41`, `\u0041`, `\u{1F600}`, `\U0001F600`                   |
| Unix timestamp       | seconds, milliseconds, microseconds or nanoseconds            |

- Each click decodes the current result again, so steps chain (for example Base64, then
  Gzip, then JWT). **Back** takes the last step away. The path above the result shows the
  steps.
- **Auto** suggests the decoder that fits the current result (compressed data by its magic
  bytes, a token by its shape, Base64 only when the result reads as text).
- Text is shown as text; binary data as a hex dump. **Copy result** copies the whole result
  (binary as hex).
- **JWT**: the card shows `alg` and the decoded header and payload. **The signature is never
  verified**; the card says so. Treat the claims as unchecked.
- **Unix timestamp**: shown in UTC and in local time.
- Limits: the selection is cut at 1 MiB, a result may grow to at most 4 MiB (a larger one
  stops with an error, which catches zip bombs), and at most 8 steps chain.
- In [presentation mode](presentation-mode.md) the card is masked like the terminal.

## Indicators of compromise

**Find IOCs** in a pane's context menu (or in the palette) searches the selection, or the
whole scrollback when nothing is selected. **Find IOCs in output** in a command block's
menu (or "Command block: find IOCs in output" in the palette) searches the block's output.

Patina finds:

- IPv4 and IPv6 addresses (all IPv6 forms, also in brackets, with a zone, which is left
  out, or with an embedded IPv4 address),
- domains with a known top-level domain (`notes.txt` or `config.json` are not domains),
- URLs and e-mail addresses,
- MD5, SHA-1, SHA-256 and SHA-512 hashes (hex of 32, 40, 64 or 128 digits).

Defanged values are read too: `hxxp://`, `hxxps://`, `fxp://`, `[://]`, `[.]`, `(.)`,
`{.}`, `[dot]`, `(dot)`, `[:]`, `[@]`, `[at]` and `(at)` are turned back before the search. The card lists each value once, with its kind
and how often it appears.

- **Chips** filter by kind. Tick values to choose them; with none ticked, an export covers
  every shown value.
- **Defanged** shows and exports values defanged (`hxxps://evil[.]example[.]com`,
  `192[.]0[.]2[.]1`, `user[@]example[.]com`); hashes stay as they are.
- **Export**: a plain list, CSV (`type,value,count`) or JSON, to the clipboard (**Copy**) or
  to a new file (type a path starting with `/` or `~/`, then **Save**). An existing file is
  never replaced; the file is readable by you only. CSV cells that a spreadsheet would run
  as a formula are guarded.
- Limits: at most 4 MiB of text, 10,000 values and 2,048 characters per value are read; the
  card says when it searched only a part. At most 500 rows are drawn; copies and saves cover
  all values.
- In presentation mode the values are masked; a copy is masked too.

### Looking up IOCs with a plugin

A plugin with the right **IOC lookup** (`ioc.enrich`, plugin API 6) adds a **Look up with
…** button to the card. Nothing is sent until you click it, and then only the ticked values
(at most 50) go to that plugin. The plugin answers per value with a verdict (malicious,
suspicious, harmless or unknown), a short text and a link; Patina shows them under the
value. A link opens only when you click its button, which names the host it leads to;
only an `https` link that passes Patina's link checks (and holds no user name) is shown. An answer that names a value that was not sent, or breaks
the format, is refused as a whole. See [Plugins](plugins.md) for granting rights.
