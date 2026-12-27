# Runbooks

A runbook is a Markdown file with the steps of a task: headings and text that explain,
and code blocks with the commands. Patina shows it in the sidebar at the right edge of the
window, step by step. You run each step yourself, one at a time, and every step asks first.

## Where the runbooks are

Put the files into the folder `runbooks` next to the config file:

```
~/.config/patina/runbooks/          ($XDG_CONFIG_HOME/patina/runbooks/)
```

Every file ending in `.md` or `.markdown` is a runbook (at most 200 are listed, sorted by
name). Patina creates the folder (only you can read it) the first time you open the
runbooks.

## A runbook

````markdown
# Restart the web service

Check the service first.

```sh
systemctl status {{service}}
```

## Restart

```sh
sudo systemctl restart {{service}}
systemctl is-active {{service}}
```
````

- The first `#` heading is the runbook's title (else the file name).
- Every fenced code block (three or more backticks or tildes) is one step. A step with
  several lines is sent as a whole, like a paste.
- Headings (`#` to `######`) and paragraphs are shown as text. Everything else of Markdown
  (lists, links, emphasis) is shown as it is written.

## Using it

1. Press **Ctrl+Shift+Alt+B** or choose **Show or hide runbooks** in the command palette.
   The sidebar opens with the list and takes the keyboard.
2. **Up/Down** choose, **Enter** opens a runbook. **Backspace** goes back to the list,
   **F5** reads the folder and the runbook again.
3. **Enter** on a step (or a click on **Run…**) opens the confirmation. It shows:
   - the pane the step goes to: the focused pane first; **Left/Right** (or the arrows)
     choose another pane of the tab,
   - a field for each variable,
   - the command exactly as it will be sent.
4. **Ctrl+Enter** or the **Run** button sends the step with Enter. Plain Enter presses
   the button with the focus, which is **Cancel** at first. **Esc** cancels.
5. The highlight moves to the next step. Nothing runs on its own: choose it again.

**Esc** in the sidebar gives the keyboard back to the terminal (the sidebar stays open); a
click into the sidebar takes it again. The shortcut closes the sidebar.

## Variables

`{{name}}` in a step is a variable, written like a snippet placeholder. The confirmation
asks for its value. Values are remembered for the other steps of the same runbook until
Patina ends; they are never written to a file.

Each value is put in like the values of [rule](rules.md) placeholders: cleaned (no line
breaks or control characters, at most 256 characters) and quoted for the shell as one word.
`echo {{word}}` with the value `a b; reboot` sends `echo 'a b; reboot'`. Patina does not run
a step when:

- a value holds a backslash or a single quote, or starts with a dash,
- a variable stands inside quotes, after a backslash or `$`, where bash evaluates
  arithmetic, among the arguments of `trap`, or in the value of a variable the
  shell runs as code later (`PS1`, `PROMPT_COMMAND` and the like),
- a line with a variable does not close its quotes (quotes over several lines work only in
  steps without variables),
- a variable stands in the text of a here-document (`<<EOF`): the shell expands `$(…)` there,
  quotes or not.

Commands that run their argument as code (`eval`, `sh -c`) and the remote command of
ssh (`ssh host cmd {{name}}`: the remote shell parses the string again, so the quotes do
not hold there) are up to the author of the runbook; check such steps before you run them.

A step without variables is sent exactly as written.

## Where a step goes

A step takes the same path as a [snippet](snippets.md) with "send Enter":

- If the pane takes part in a [broadcast](broadcast.md), the step goes to every
  participating pane; the confirmation says how many. A step with several lines asks again
  before it goes to several panes.
- A dangerous command for a [live host](live-hosts.md) asks again in the live host
  confirmation.

## Evidence log

If the [evidence log](evidence-log.md) runs for a pane the step reaches, the log gets a
note: `runbook step 2 of 5 in "Restart the web service": sudo systemctl restart {{service}}`.
The note shows the step as written, with the variables, never their values. The command
itself is logged like any typed command.

## Limits

- A runbook file is read up to 256 KiB; a larger one is refused.
- At most 200 steps and 2000 headings and paragraphs per runbook; a step has at most 4096
  bytes and 12 variables.
- A step that is too long, holds control or invisible characters other than tab and line
  break, or whose code block is not closed is left out. The sidebar says how many were left
  out and why. Patina never shortens or cleans a step: a shortened command is another
  command.

## Security

A runbook can come from someone else. Read a step in the confirmation before you run it:
Patina shows exactly what it sends. Nothing is sent without that confirmation, nothing runs
on its own, and the live host guard and the broadcast questions apply as for a paste.
