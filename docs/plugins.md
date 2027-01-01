# Plugins

This page is about using plugins. Writing your own is explained in the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/).

A plugin adds to Patina: a view in a [sidebar](plugin-sidebars.md), a whole pane or tab, fields
and buttons above and below a terminal, marks on terminal text with a card when you point at
one, entries in the context menu and the command palette, items in the top bar and status bar,
and a page in the settings. A plugin is a `.patina-plugin` file, either a WebAssembly component
or a few Lua files. It runs in a sandbox: no files, no programs, no network of its own, and only
what you allow.

## Installing

**Settings → Plugins & modules → Plugins** holds everything: Install from file, the repositories and their plugins,
the installed plugins.

- **From a file:** enter the path of a `.patina-plugin` file and press **Load**, or drop the file on
  the window (X11 only, see [Drag and drop](drag-and-drop.md)).
- **From a repository:** see [Plugin repositories](#plugin-repositories) below.

Nothing is installed before you have read the **review** and pressed **Install**.

## The review

The review shows the name, author, version, whether and by whom the plugin is signed, and
**every right it asks for with its reason, each with a switch of its own**, and every network
target it wants to reach, each with a switch. Untick what you do not want to give; a right you do
not tick is never granted, and the plugin has to cope without it. A plugin that can read a pane
and can also type, reach the network or publish data is marked **powerful**.

A plugin that is **not signed**, or is signed with **another key** than the one Patina remembers
for it, is installed only after you say an explicit "yes" to the warning. Patina remembers the key
of the first signature of a plugin, also after you removed the plugin.

An **update** that asks for nothing new keeps your choices. One that asks for a **new right or
a new network target** shows you what is new and asks again; your answers for the rest stay.
The new version never widens anything by itself.

A new plugin starts switched on. An update keeps the switch: a plugin you switched off stays off.

## The rights

| Right | What it allows |
|---|---|
| `dock.sidebar` | a view in a [sidebar](plugin-sidebars.md) |
| `dock.pane` | a pane type: a whole pane or tab, possibly with a terminal below |
| `dock.pane.header`, `dock.pane.footer` | fields, badges, buttons above and below a pane |
| `dock.mark` | marks on terminal text |
| `dock.hover` | a card with text and buttons when you point at a mark |
| `dock.menu` | entries in the context menu |
| `dock.command` | commands in the palette and shortcuts |
| `dock.topbar`, `dock.statusbar` | items in the top bar and the status bar |
| `dock.settings` | a page in the settings window |
| `net.fetch` | https requests to the targets you approved, and to an address you type in a plugin's setting (public addresses only, unless the plugin says it needs a local one) |
| `secrets.use`, `secrets.list` | naming one of your secrets in a request (the plugin never sees it), knowing which names exist |
| `pane.read`, `pane.selection`, `pane.cwd` | reading what a pane shows, its selection, its folder |
| `pane.host` | the host, user and protocol of a pane's connection (never a password; masked while presenting) |
| `pane.send` | typing text into a pane |
| `commands.run` | running commands of other plugins |
| `commands.patina` | starting the Patina commands the plugin lists; every run asks you and shows the arguments |
| `dock.open` | opening its own sidebar view without a click of yours |
| `files.dialog` | one file you pick in a dialog of Patina; the plugin never gets a path |
| `events.<kind>`, `events.publish` | receiving events (a pane opened, a command finished ...), sending its own |
| `ui.toast`, `clipboard.write` | a short notice, putting text on the clipboard |
| `store`, `settings`, `timer`, `log` | its own storage and settings, timers, its log lines |
| `dock.refresh` | asking Patina to draw a view again |

Text a plugin types into a pane always needs your answer first, and the question shows the
whole text. A plugin never reads a secret: it names it in a request, and Patina adds the value.

Plugin API 7.1 added the rows `commands.patina`, `pane.host`, `dock.open` and `files.dialog`
(a plugin that needs them says `api = "7.1"` and an older Patina refuses it). Every run of a
Patina command by a plugin is a question to you with the plugin, the command and its arguments;
for a command that takes a host or a text (`hosts.connect`) you answer each time, there is no
"always". The system policy can deny or limit `commands.patina`, `commands.patina.risky`,
`pane.host`, `dock.open` and `files.dialog` like every right.

## How Patina asks

A right the plugin has been granted is used at once. Besides, every use goes through one rights
engine that Patina uses for plugins, scripts, the AI and relay roles, and it can ask you. Each
right has a level: allowed, **ask**, **ask every time** or denied. When it asks you answer **once**
(this use), **for this session** (until Patina ends) or **always**; or you say **never**, and the
right is denied from then on. Settings → Security & privacy → Rights & log shows and changes these answers per plugin and
right, and every decision is written to its decision log with names and never with values.

A plugin that is denied a right gets an error from that call and has to cope; it is never
stopped for it.

### The policy

The administrator's [policy](policy.md) is a wall above your answers, and the stricter rule always
wins:

- **deny** refuses a right for everybody;
- **only** lists the hosts, providers or other resources a right may be used on, **never** lists
  those it is never used on;
- a **ceiling** is the most open level a right may have;
- a **lock** makes your answers for that right count for nothing.

A right can be named by a pattern such as `dock.*`. A right the policy denies is never ticked in
the review and is refused at every use; a plugin the policy does not allow is greyed out and can
only be removed.

## Plugin repositories

A repository is a web address with a signed list of plugins. Patina has none built in. Add one
under **Settings → Plugins & modules → Plugins → Repositories** with its address and the fingerprint of its key, as
its owner published it elsewhere: Patina pins that key and never takes it from the server, and
every later list must be signed with it. A list signed by another key, an older list than the
last one and a package that differs from its entry are refused. Patina contacts a repository only
when you press **Fetch**, **Install** or **Update**, over https, and, if you switched it on for
that repository, once a day (see below). **Fetch** shows the plugins the
list offers under **Available plugins**; **Install** and **Update** download the package, check it
against its entry and open the usual review. An administrator can add repositories in the
[policy](policy.md); they are marked and cannot be removed. To run a repository of your own, see the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/repository.html).

Each repository has three choices of its own, all **off until you switch them on**:

- **Use this repository** (your own repositories; one the policy sets stays as it is set): off,
  Patina does not contact it at all.
- **Look at its list once a day**: Patina fetches the list about once every 24 hours (and only
  while Patina runs) and shows a notice when it offers a newer version of a plugin you have
  installed. It only looks: nothing is downloaded or installed, and no other repository is
  contacted without your click.
- **Trusted**: plugins of this repository install and update **without the review**. It is bound
  to the fingerprint pinned for the address (a repository that comes back with another key is not
  trusted) and still needs the policy to allow it. Even then the review opens whenever a package
  asks for something new that is risky: a right the review marks (what a pane shows, typing into
  panes, and the like) or a new server. An update that asks for nothing new keeps your choices as
  they are, including rights you took back. After such an install the page says so, and the
  rights are under **Rights** as usual.

In the review of a package from a repository you can also **trust its signing key**: from then on
packages of repositories signed with that key install and update without the review in the same
way. The trusted keys are listed under **Repositories** with a button to forget them. A package
you load from a file, or whose signature is missing or changed, always opens the review.
Administrators switch trusting off with `deny = ["plugin.trust.*"]` or limit it to named
repositories and keys ([policy](policy.md)).

## Managing plugins

The installed plugins are tiles with the name, version, author, the state (running, off,
failed), the rights and **powerful** where it applies.

- **On/off switch:** a plugin that is off adds nothing: it is gone from menus, palette, bars and
  settings and its timers stop. Its settings and storage stay. It is also on the page
  **Settings → Plugins & modules → Modules**, like Patina's own features.
- **Rights** shows the plugin's rights with a switch each, the network targets with a switch
  each, and who signed it.
- **Update to X** appears when a list you fetched offers a newer version; it opens the review.
- **Remove** removes the plugin and what it stored. Patina still remembers its signing key.

### Settings of a plugin

A plugin can have a page of its own in the settings window, with a
switch, number, text, choice or colour for each of its settings. Every field is checked as you
type, has a default and takes part in the search and in **Reset**. Values are kept on this device
only and are not part of an export. A text field marked as a secret hides what you type.
A choice can show its value in a colour, a plugin can add a button that runs one of its commands,
and a list of rows it fills in for you to read (Patina draws all of it; the plugin only names a
colour of the design and gives text).

## Network

A plugin can reach only the https targets it lists and you ticked, on the port it lists. Each
target has its own switch in the review and on the plugin's page. A plugin that needs a token
names a secret of yours; Patina adds the value to requests to the approved target and the plugin
never sees it. A plugin can also let you type the address of your own server in its settings:
the review shows the pattern it may match (a tick, like a target), a change waits for **Apply**,
and only public addresses are used unless the plugin says it needs a local one. Removing a target, switching the plugin off or removing it ends its requests.

## Safe mode and policy

- `patina --no-plugins` (or `PATINA_NO_PLUGINS=1`) starts Patina without any plugin.
- The policy can forbid plugins altogether, or single rights and targets (see above).

## Where things are

A plugin lives in `plugins/<id>/` of the data folder (mode 700). What you granted is in
`plugin-consent/<id>.toml` next to it and the remembered signing keys in `plugin-keys.toml`, so an
update replaces the plugin and never your choices. The repositories you added are in
`plugin-repos.toml` beside the config file. Every start checks the files again; a changed
file or another signer keeps the plugin from loading.

## Writing plugins

The [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/) has the guide, the
reference of every dock point and the tools to pack, sign and publish. The folder
[examples/plugins](https://github.com/chrweiss123/patina/blob/main/examples/plugins/README.md)
has the Rust SDK and the example plugins.
