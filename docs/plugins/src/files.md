# Files

A plugin has no file system, also with API 3. It can hand the user a file to save (an export)
or ask the user for a file to open (an import): Patina shows its own dialog, the user picks the
file and confirms, and the plugin gets the outcome in a `file` call (API 3).

```text
 Patina ── command "export" ─────────────────────────────▶ plugin
        ◀── {"file":{"save":{"name":"filters.json","text":…}}} ──
 dialog: the user picks ~/exports/filters.json, "Save"
 writes the file (new, mode 600)
        ── file {"file":{"op":"save","result":"saved","name":"filters.json"}} ──▶
        ◀── {"actions":[{"status":{"text":"Exported"}}]} ──
```

## No right needed

Saving and opening needs no right in the manifest and no extra question: the user's choice in
the dialog is the confirmation, every time. The plugin never sees a path or a folder, only the
name of the file the user chose, and for an open its content. Nothing else on disk is reachable.

## Saving a file

Answer a command, a sidebar event the user started (see [Rules](#rules)) or a `file` call with
`file.save`:

```json
{"file":{"save":{"name":"filters.json","text":"[{\"on\":true}]"},"state":"anything"}}
```

- `name`: the suggested file name; a plain name, no folder (no `/`, no control characters,
  not `.` or `..`).
- `text` (UTF-8) or `base64` (any bytes): one of the two. The content travels in the answer, so
  the answer limit of 16 MiB bounds it: about 16 MiB of plain text, about 12 MiB of bytes as
  base64 (less for text with many characters JSON must escape).
- `state`: optional, at most 64 KiB, comes back in the `file` call.

The dialog suggests `~/<name>`; the user can change the folder and the name. Patina writes a new
file with mode 600. It never replaces an existing file and never writes through a link: the
dialog says the name is taken and the user picks another one.

## Opening a file

```json
{"file":{"open":{"extensions":["json","csv"],"max_bytes":1048576,"binary":false},"state":"s"}}
```

- `extensions`: what the user may pick, without the dot, letters and digits (case does not
  matter, at most 32). Missing or empty: any file.
- `max_bytes`: the largest file the plugin takes (default and most: 64 MiB). The `file` call's
  request may be as large as the file needs (base64 or escaped text included), and the call gets
  memory and time in proportion; channels and Git are left out of it first if needed.
- `binary`: `false` (default): the content comes as `text` and must be UTF-8; `true`: as
  `base64`.

Only a regular file is read (no folder, pipe or device), and a link is not followed.

## The `file` call

```json
{"api":3,"call":"file","lang":"en","settings":{…},
 "file":{"op":"open","result":"opened","name":"filters.json","text":"…","state":"s"}}
```

- `op`: `save` or `open`.
- `result`: `saved`, `opened` or `cancelled` (the user closed the dialog; nothing was written
  or read).
- `name`: the chosen file's name, never its folder.
- `text` or `base64`: the content of an opened file.

The request carries the plugin's settings (and channels and Git, as a command's would). The
answer is handled like the answer to a command: it may show a hint, type into the pane the
command started in, ask for requests, or ask for another file (not after `cancelled`: the user
said no, and an answer that asks again is refused as invalid).

## Rules

- Only the answer to something the user did may ask for a file: a command, its `fetched` calls,
  a `file` call, or a sidebar event the user started (opening the sidebar, a button, a row
  action, submitting a form; not a selection, a filter or a form change). A background call
  (`status`, `refresh`, `start`, `timer`, rule events) that does is refused as an invalid
  answer. A dialog never pops up on its own, and never again in the answer to the `file` call
  of a dialog the user cancelled.
- One dialog per window at a time: a request while one is open is dropped (the action log says
  so).
- A `file` key in the answer of an API 1 or API 2 plugin is ignored, as before.
- An answer that asks for requests (`fetch`) cannot ask for a file in the same answer; ask in
  the answer to the `fetched` call.
- Presentation mode masks the path, the names and the errors in the dialog; the path can only
  be changed with presentation mode off.

## With the Rust SDK

```rust
use patina_plugin_sdk::{Call, Request, Response};

fn handle(request: &Request) -> Response {
    match request.call() {
        Call::Command("export") => Response::save_text("filters.json", &filters_json(request), None),
        Call::Command("import") => Response::open_file(&["json"], Some(1 << 20), false, None),
        Call::File(result) if result.cancelled() => Response::empty(),
        Call::File(result) if result.op == "open" => match result.bytes() {
            Some(bytes) => import(&bytes),
            None => Response::error("Nothing to import"),
        },
        Call::File(_) => Response::status("Exported", 5),
        _ => Response::empty(),
    }
}
```

`Response::save_bytes` saves binary data (base64 is done for you); `FileResult::bytes` decodes an
opened file either way. A `FileRequest` can be set on any answer (`response.file = Some(…)`), for
example together with a status hint.
