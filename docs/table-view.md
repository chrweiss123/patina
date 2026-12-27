# Table view

The table view shows the output of a finished [command block](command-blocks.md)
as a table or a tree, to filter, sort and copy it.

## Opening it

**Open as table** is in the block menu (a right click inside the block, **More…**
in its header, Shift+F10 on the selected block) and in the command palette as
"Command block: open as table" (the selected block of the focused pane, else its
newest finished one). It is offered only when the output reads as one of:

| Output                                   | Shown as                         |
|------------------------------------------|----------------------------------|
| CSV with a header row (`,` or `;`)       | table                            |
| TSV (tab separated) with a header row    | table                            |
| a JSON array of objects                  | table, a column per key          |
| JSON lines (one object per line)         | table, a column per key          |
| any other JSON object or array           | tree: path and value per node    |

CSV fields may be quoted (`"a, b"`, `"say ""hi"""`, line breaks inside quotes).
A CSV is recognised when the delimiter splits the header into two columns or
more and at least half of the rows have as many fields; shorter rows get empty
cells, longer ones add columns named by their number. A byte order mark at the
start is ignored. JSON keys keep the order the program printed them in; nested
values in a table cell are shown as compact JSON, and a tree shows the size of
an array (`[3]`) or object (`{2}`).

There is no shortcut.

## Using it

- **Filter**: the field at the top has the keys when the view opens. Only rows
  with a cell that contains the text are shown (case is ignored).
- **Sort**: click a column header (or Tab to it and press Enter or Space). A
  second click sorts the other way. Numbers sort by value and before text, text
  ignores case, empty cells come last. A tree keeps its order.
- **Copy as CSV** and **Copy as Markdown** copy the rows as shown: filtered and
  sorted, with the header. CSV quotes a field with a comma, quote, line break or
  blanks at either end and doubles its quotes; Markdown puts each cell on one
  line and escapes `|` and Markdown's other special characters.
- **Formula guard** (on by default): in the CSV copy a cell that starts with
  `=`, `+`, `-`, `@`, a tab or a carriage return gets a leading `'`, so a
  spreadsheet shows it as text and never runs it as a formula. Plain numbers
  such as `-5` stay as they are. Switch it off in Settings → Terminal →
  Advanced → "Guard CSV copies against formulas" (`csv_formula_guard`). The
  Markdown copy is not changed.
- Tab moves between the field, the headers and the buttons; Escape closes the
  view, also from the field.

## Limits

- Outputs larger than 4 MB, or JSON nested deeper than 32 levels, are not
  offered.
- At most 10,000 rows and 100 columns are read; the view says when more were
  left out.
- At most 300 rows (and 4,000 cells) are drawn; the filter and the copies cover
  every row read. Cells are drawn on one line and cut after 60 characters.
- The output is the screen text of the block: what scrolled out of the
  scrollback is gone, and a program that draws its own table with spaces is not
  CSV.

## Security notes

The output comes from a program, so the readers are bounded in size, rows,
columns and depth (checked before the JSON parser runs) and are fuzzed
(`table_parser`). Control and invisible characters (bidi marks, zero-width
characters) are removed from every cell; line breaks and tabs stay only in the
CSV copy. Nothing is written to disk or sent anywhere; the data stays in memory
while the view is open. A program's output can hold spreadsheet formulas (CSV
injection, for example `=HYPERLINK(...)` or `=cmd|...`): the formula guard
defuses them in the CSV copy unless it is switched off.
