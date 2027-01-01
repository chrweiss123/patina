# Profiles

A profile is a named way to start a local shell: the shell and its
arguments, the start directory, a colour scheme for the terminal text area and
a few environment variables. The built-in profile **Default** (not stored,
cannot be changed) starts your usual shell.

* **+** (and Ctrl+Shift+T) opens a tab with the **default profile**. The small
  arrow next to **+**, or a right click on it, opens a menu of all profiles;
  Up/Down, Home/End, Enter or Space, Esc work like in the context menu. The
  [command palette](command-palette.md) has "New tab: &lt;profile&gt;" for each one.
* Manage them under **Settings → Terminal → Profiles** (at most 64): add, duplicate, delete (asks
  first), edit, and **Use for new tabs**. Changes are saved in the
  [configuration file](configuration.md) after a short pause in typing;
  hand-edits take effect within about two seconds.
* A split pane starts with the profile of the pane it is split from, in the
  same directory. The start directory of a profile only counts for new tabs.
* Changes to a profile reach its open panes as far as they can: a new **name**
  and a new **colour scheme** apply at once (the panes follow a rename);
  shell, arguments, start directory and variables apply to panes started
  afterwards (the page says so).
* The session remembers the profile **name** per pane. A profile that no
  longer exists gives the default profile, quietly (one line in the log).
* **Colour scheme** (Global, System or any of the [colour schemes](colour-schemes.md)) paints the terminal text area
  of that profile's panes (and the pane's own surface) in that scheme; the
  window, its bars and dialogs always follow the global scheme.
  "System" follows the window when it follows the system, otherwise it follows
  the desktop's scheme on its own (as "Follow system" does, see Settings).
* **Arguments** are split on white space; `'...'` keeps everything, `"..."`
  understands `\"` and `\\`, a backslash makes the next character literal.
  Nothing is expanded (no `$VAR`, `~`, globs or commands) and nothing goes
  through a shell: program, arguments, variables and directory are handed to
  the new process directly. The shell integration (command blocks) is used for
  bash, zsh and fish **without arguments**; with arguments the shell starts
  exactly as given.
* **Environment variables** are `NAME=value` (letters, digits and `_`; at
  most 32 variables, 1024 characters per value). **Do not put secrets here: they
  are stored in plain text in the config file.** Variables that would change
  how Patina starts the shell or load code into programs at start-up are refused
  (`LD_*`, `BASH_ENV`, `ENV`, `PROMPT_COMMAND`, `SHELLOPTS`, `BASHOPTS`, `PS0`,
  `PS1`, `PS2`, `PS4`, `BASH_FUNC_*`, `ZDOTDIR`, `TERM_PROGRAM`, `TERM_PROGRAM_VERSION`,
  `PATINA_*`, `HOME`, `SHELL`, `XDG_CONFIG_HOME`, `XDG_RUNTIME_DIR`, `XDG_DATA_DIRS`,
  `INPUTRC`, `GCONV_PATH`, `LOCPATH`, `NLSPATH`,
  `GLIBC_TUNABLES`, `PYTHONSTARTUP`, `PERL5OPT`, `NODE_OPTIONS`, `RUBYOPT`,
  `JAVA_TOOL_OPTIONS`) with a notice; `PATH` is fine. This guards against mistakes;
  the file belongs to you.
* If the shell does not exist or is not executable, or the start directory is
  not a directory, the pane starts with your usual shell or directory and a
  notice says so; a broken profile never leaves a dead pane. Only the profile's
  name and the kind of problem are logged, never a value.
* Host groups, `ssh` and `tsh` panes keep their own start; profiles are for
  local shells.

Example:

```toml
[general]
default_profile = "Work"         # unknown or empty: the built-in profile

[[profile]]
name = "Work"                    # unique, at most 40 characters
shell = "/usr/bin/zsh"           # program name or absolute path; "" = your usual shell
args = ["-l"]
cwd = "~/work"                   # absolute or ~/...; "" = the directory of the current pane
scheme = "patina-light"          # "global" (or ""), "system", or any scheme id (see Colour schemes)
env = ["EDITOR=vim", "AWS_PROFILE=staging"]   # NAME=value; no secrets, plain text!
log_highlight = true             # optional: log highlighting in its panes; absent: the global switch
```

A broken `[[profile]]` entry (no name, duplicate name, wrong type, bad
variable) is reported in the notice bar and costs only that entry or value.
