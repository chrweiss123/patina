# Plugins

This page is about using plugins. Writing your own is explained in the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/).

Plugins add palette commands, hosts for quick connect, snippets and a short
hint in the header; with your approval they can also fetch data from servers
you allow and share data with other plugins (see below). Plugins of API 3 can
also show notices, an element of their own in the header, desktop
notifications and [sidebars](plugin-sidebars.md) of their own (see
[Plugin API 3](#plugin-api-3)). A plugin is a `.patina-plugin` file (a tar archive with
`manifest.toml`, `plugin.wasm` and optionally a minisign signature). It is
installed into `~/.local/share/patina/plugins/<name>/` and asks for rights,
which you confirm once, as a list, when you install it (each one ticked, with
a switch to untick it) and can take back at any time; nothing asks again
later:

| Right | What it allows |
|---|---|
| `palette` | commands in the command palette |
| `status` | a short hint in the header (API 3: an element of its own there) |
| `hosts` | hosts for quick connect |
| `snippets` | snippets (they never press Enter by themselves) |
| `screen.read` | read the active pane's screen when you run one of its commands |
| `pane.send` | type text into the active or the next pane |
| `network` | HTTPS requests to the servers you approved (API 2) |
| `channel.publish` | publish small data for other plugins in its own channels (API 2) |
| `channel.read` | read the channels of other plugins you approved (API 2) |
| `rule.events` | receive the events of your [rules](rules.md) that name the plugin (API 2) |
| `rule.suggest` | suggest rules, which you accept one by one (API 2) |
| `pane.git` | the Git branch and remote of the active pane's folder, from the [Git info](git-info.md) (API 2) |
| `notify` | desktop notifications, named with the plugin (API 3) |
| `panel` | [sidebars](plugin-sidebars.md) of its own (API 3) |
| `ioc.enrich` | the IOCs you tick in the [IOC card](soc-tools.md#looking-up-iocs-with-a-plugin), on your click, answered with verdicts (API 6) |

A plugin with `screen.read` and `pane.send`, with `screen.read` and
`network`, or (API 3) with `screen.read` and `channel.publish`, is marked as
**powerful** everywhere; from API 4 on `menu.selection` and `hover.host` (from API 6 on also
`ioc.enrich`) count like `screen.read` here. Text a plugin types into a
live pane, or into several panes (broadcast), always needs your confirmation
first; the question shows the whole text and whether Enter is pressed after it.
A plugin's snippet whose text holds a line break asks the same way before it
is inserted, into any pane: a shell without bracketed paste runs each line as
it arrives. A one-line snippet is inserted at once and waits on the command
line.
A plugin can send at most 4 KiB without control characters, five times in 10
seconds. `files` and `programs` are known but refused in this version (a
plugin's save or open dialog needs no right: you pick the file yourself).

**Network.** A plugin of API 2 lists the servers it may contact in its
manifest (DNS names, at most 8); each one has a switch of its own, ticked in
the install review (an update signed with the same key keeps the servers you
approved and ticks new ones; an unsigned one or one with another key starts
with all off).
The plugin itself still has no network: it answers with the requests it wants,
Patina checks each one (HTTPS to an approved server only, GET or POST, a few
allowed headers, no cookies), makes it in the background and calls the plugin
again with the responses. Certificates are checked against the system's CA
bundle (Mozilla's roots when there is none), redirects are never followed, responses are limited to 64 KiB of text,
and a plugin makes at most 10 requests a minute (API 3: responses up to 16 MiB,
or up to 64 MiB if the manifest asks, gzip, and 120 requests a minute). Every request is logged with
server, status and size, never its content. A plugin with a `refresh_interval`
is called on its own every 30 seconds to 24 hours (for example to fetch a
status). Revoking a server, switching the plugin off or removing it ends its
running exchanges: no further request is made, and nothing that comes back
afterwards (the response to a request already on its way, or the plugin's
answer) is used.

**Tokens.** A plugin that needs an API token says so in its manifest
(`[secret]`: a label, the header and the servers it is meant for). You type the
token on the plugin's page; Patina keeps it only in the system keyring
(Secret Service, such as GNOME Keyring or KWallet), never in a file. The plugin
never sees it: Patina adds it to requests to those servers only (and only to
servers you approved), and replaces it with `•••` wherever a response repeats
it. Without a keyring nothing can be stored and the plugin runs without the
token. A locked keyring asks to be unlocked only when you act (saving or removing
the token, removing the plugin, "Unlock"), never for a request in the background.
Removing the plugin removes its token (Patina tells you if it could not). The
saved token stays with an update only if the update is signed with the same key
and sends the token the same way (header, prefix) to the same servers; the review
says so. Any other install (an unsigned file, another key, a changed `[secret]`)
removes it first (if the keyring cannot remove it, nothing is installed), and you
enter a new one.

**Channels.** A plugin of API 2 can share small data with other plugins: one
that declares channels in its manifest publishes small JSON values there,
always under its own name (`<plugin>.<channel>`; limits in the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/channels.html)).
Another plugin lists the channels it reads, and you approve each one in the
review or on its page; they start switched on, since reading shares nothing
with the outside, and an update keeps the ones you switched off. Channels live in memory only and go when their
plugin stops. Only the answers of background calls (status and refresh) may
publish, never a command, so what a pane shows cannot flow into a channel.
Publishing is logged with the size, reading with the number of new values,
never the data. Reading adds no way out: what a plugin can do with the data
is still limited by its other rights.

Plugins run as WebAssembly in a sandbox (Wasmtime): no system interface at all
(no WASI: no files, no network, no programs), a fresh instance per call, a
memory limit (128 MiB; more only for a call that reads a large network answer),
a CPU budget per call and a time limit (a call is stopped after 2 seconds). A
plugin that keeps failing is stopped. Plugins exchange plain JSON through two
exported functions; the only host functions are those of a plugin's own
key-value store (API 3, see
[Storage](https://chrweiss123.github.io/patina/docs/plugins/storage.html)). Every plugin action is logged (time, plugin,
right, pane; never the text) in `plugins.log` in the state folder.

* `patina --no-plugins` (or `PATINA_NO_PLUGINS=1`) starts a separate Patina
  without any plugin (safe mode).
* `patina --check-plugin file.patina-plugin` checks a plugin file (format,
  manifest, signature, module) and calls it once, without installing it. The
  requests it asks for are checked against its servers but never sent, and no
  token is read.
* `[plugins] enabled = false` in the [system policy](policy.md) switches all
  plugins off.
* `patina --plugin-tool` packs and signs plugins and builds and checks plugin
  repositories (for authors; see the
  [plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/)).

Unsigned plugins get a strong warning; a signed plugin's key is remembered at
the first install, and a later version signed with another key is called out.
The signatures of manifest and module are bound to each other, so parts of
different versions cannot be combined.

## Plugin API 3

Plugins written for plugin API 3 (Patina 2.0) can do more, with the same
rights and the one confirmation at install. Plugins of API 1 and 2 keep
working.

* **Notices**: short messages at the bottom of the window (info, warning,
  error), always with the plugin's title, sometimes with a button that runs one
  of its commands or opens its sidebar. They need no right; at most 10 a minute
  per plugin. A plugin's error shows as such a notice too.
* **Header element**: with the right `status`, a plugin has an element of its
  own in the header: a text, an icon and a colour for its state (green, blue,
  copper, red, grey), a tooltip with its name, and a click that opens its
  sidebar or runs a command. Elements that do not fit are left out; the tabs
  keep their room.
* **Desktop notifications**: with the right `notify`, sent like Patina's own,
  with the plugin's title in front; at most 10 a minute per plugin.
* **Sidebars**: with the right `panel`, lists, tables and editors of the plugin
  in the sidebar; see [Plugin sidebars](plugin-sidebars.md)
  (**Ctrl+Shift+Alt+G**).
* **Hosts with more**: a plugin's hosts in quick connect and the
  [host cockpit](host-cockpit.md) can have a subtitle and a severity badge
  (such as "2 crit" in red).
* **Timers and a store**: a plugin sets its own intervals and keeps its data
  (filters, the last list) in a store of its own in
  `~/.local/share/patina/plugin-data/<plugin>/` (at most 16 MiB; folder 700,
  file 600). Removing the plugin removes it; it is not part of an export.
* **Export and import**: a plugin can ask to save or open a file. Patina shows
  its own dialog, you pick the file and confirm; the plugin gets only that
  file (never its folder), and an existing file is never replaced.

[Presentation mode](presentation-mode.md) masks everything these show, desktop
notifications included (the desktop shows them on the shared screen too).

## Plugin API 4

Plugins of API 4 (Patina 2.2) can add to Patina's own interface, each part with a right of its
own in the install review:

* **Context menu entries** for a pane, for selected text and for a host name (the one under the
  pointer, else the pane's host), named after the plugin. A click hands the plugin only what the
  entry is for.
* **Host cards**: while the pointer rests on a host name in the output, a card of the plugin
  shows right below the name, or above it in the bottom rows, never over it (asked once a
  minute at most per name). A card button (API 5) takes a click only after the pointer has
  moved onto the card, so a click meant for the name never lands on a button.
* **Badges** in the header row of panes to the hosts the plugin names, such as "2 alarms".
* **Header bar entries**: up to two short texts beside the meter, the plugin named in the
  tooltip. They show also while the meter is off; hide them in Settings → Performance meter.
* **Shortcuts** for its commands, which you change in Settings → Keyboard shortcuts.

Presentation mode masks host names and users in all of them.

## Installing and managing plugins

Settings → **Plugins**, from top to bottom: Install from file, the
repositories and their plugins (see below), the installed plugins, Activity.

* **Install from file**: enter the path of a `.patina-plugin` file and press
  "Load" (on X11 you can also drop the file on the window). Nothing is
  installed yet: a review shows the title, author, version, the signature and
  each right with a switch. Everything the plugin asks for (rights, servers,
  channels of other plugins) is ticked: the review is the one confirmation;
  untick what you do not want before pressing Install. Rights the system
  policy denies are never ticked.
  A plugin that is not signed, or whose signing key changed, can only be
  installed after ticking "I trust this plugin" (or "I trust the new key").
  A new plugin starts switched on. A new version of an installed plugin (an
  update, a replacement or an import) keeps its on/off switch: a plugin you
  switched off stays off.
* **Installed plugins** are tiles, two to a row. A tile shows a monogram (the
  first letter of the name; Patina never shows images from a plugin), the
  name, version, author and the on/off switch; where the plugin came from
  (File, Imported, Official, the name of a repository, or Repository
  removed); Signed or Unsigned; its state (Running, Off, Failed, Suspended);
  its rights and "Powerful plugin". **Update to X** appears when its
  repository offers a newer version. **Settings…** opens the plugin's page,
  **Remove** removes it.
* **Activity**: the newest entries of the action log (time, plugin, right,
  pane, result, and server, status and size of network requests and whether
  the token went along; never any content), with "Clear". The log scrolls in
  a view of its own; the page does not grow with it.

A plugin the system policy does not allow is greyed out: its switch is locked
and it has no page, but it can still be removed.

**The plugin's page** (Settings… on its tile; Back returns to the list) has
four tabs. It opens on Settings if the plugin has any, else on Overview.

Its head shows the plugin's monogram, name, version and author, badges for
its state, the servers it may reach (masked in presentation mode) and the
rights that put something on the screen (sidebars, notifications, header
element, header bar), and the buttons **Open sidebar** (when it has
sidebars) and **Switch off** / **Switch on**.

* **Overview**: version, author, description, where it came from, its signing
  key and folder, and why it does not run.
* **Settings**: its settings fields and tokens (see below).
* **Rights**: its rights, the servers it may contact and the channels it
  reads, each with a switch, and why the plugin counts as powerful.
* **Log**: the entries of the action log for this plugin, in a view that
  scrolls by itself.

**Removing** asks "Remove “…”?" with two ticks, both on at first: **Also
delete its settings** and **Also delete its saved tokens** (each only shown
when there is something to delete). Untick one to keep those values for a
later reinstall. The plugin's signing key always stays remembered.

### Settings of a plugin

Some plugins have settings fields (text, number, switch, choice, list,
secret): a path on your server, the hosts to watch, a second token. They are
in the section **Settings** of the plugin's page, with the plugin's own labels
and descriptions.

* Plugins of API 5 may mark the options of a choice with colour dots and
  offer multi-selects (a group of chips: click to switch an option on or
  off). A value that differs from the plugin's default is marked with a
  dot. On a wide page the cards of sections stand in two columns. A plugin of
  API 5 may also put one line at the foot of its page (for example when it
  last fetched); **Reset all** there fills in the defaults like **Reset to
  defaults**.
* Every field is checked while you type; a field that is not valid says why,
  and **Save** stays off until all are valid. **Cancel** goes back to the
  saved values, **Reset to defaults** fills in the plugin's defaults (saved
  only with Save). A list field takes one entry per line.
* Secret fields are tokens: kept in the system keyring like the token above,
  never in a file, never seen by the plugin.
* The other values are saved in
  `~/.config/patina/plugin-settings/<plugin>.toml` (mode 600) on this device
  only; they are not part of an export. An update keeps them, unless it is
  signed with another key or is unsigned where a signed version was
  installed: then the values start with the defaults. A saved value the new
  version does not accept falls back to its default, with a note on the page.

## Plugin repositories

A plugin repository is a web address with a signed list of plugins. Patina
comes with the official repository, **Patina examples**
(`https://chrweiss123.github.io/patina/plugins/`: the example plugins, signed
with Patina's release key). Your administrator can add repositories in the
[system policy](policy.md), and you can add your own.

**Patina contacts a repository only when you ask:** **Fetch** loads the lists
of the enabled repositories, **Check** (when adding one) loads its key and
list, **Install**, **Update** and **Replace** load one plugin file. Nothing is
requested at start or when the page opens. The switch **Check for plugin
updates once a day** (off by default) fetches only the lists (a minute after
the start, then once a day) and tells you when an update is waiting; nothing
is installed without you. Every request is a line in the Activity log.

**Available plugins** (after Fetch) lists the plugins of all enabled
repositories with title, version, author, repository, description, the rights
they ask for and "Powerful plugin". Search, or filter by repository. Each
plugin has one control: **Install**; **Update** (a newer version from the
repository it came from); **Replace** (installed from a file, an import or
another repository: take this version, then updates come from here); or a
state such as Installed, Older than installed, Needs Patina X, or Not allowed
by the system policy.

Every install goes through the same review as a plugin file (except from a
[trusted source](#trusted-sources)). For an update the
review shows **Changes**: new rights, servers, channels to read and token
fields, and what it no longer asks for. Rights of the installed version stay
on (when the update is signed with the same key), rights you switched off stay
off, and new rights and servers are ticked. An update with another key or
unsigned where a signed version was starts with the low-risk rights only and
every server off.

**Repositories** shows each repository with its name (Official, or Set by the
system policy), address, the end of its key and its state (Not fetched yet,
Fetched with time and number of plugins, or an error). Its switch turns it
off; the repositories of the system policy are always on. **Remove** (own
repositories only) removes it and its cached list; its plugins stay installed.

**Add repository…** opens a form: Name (optional), Address (`https://…/`) and
Key (optional: the key line of the repository's `minisign.pub`, from its
owner). **Check** loads the repository's key and list and shows them: compare
the key with the one the owner publishes. **Add** pins that key; every later
list must be signed with it. If you typed a key, Check refuses a repository
with another one.

If a list is suddenly signed with another key, has a bad signature or is older
than the last one, the repository is **blocked**: Patina does not use it until
a Fetch succeeds again. If the owner announced a new key, remove the
repository and add it again.

HTTPS only, no redirects, and plugins from a repository must be signed; the
details are in [SECURITY.md](https://github.com/chrweiss123/patina/blob/main/SECURITY.md#plugin-repositories). Your
repositories and the two switches are saved in
`~/.config/patina/plugin-repos.toml`, the cached lists in
`~/.local/share/patina/repos/`. To run a repository of your own, see
[the repository page](https://chrweiss123.github.io/patina/docs/plugins/repository.html)
of the plugin documentation.

## Trusted sources

For plugins you rely on (for example your company's repository or the key
your company signs its plugins with), you can skip the review: plugins from a
**trusted source** install and update at once, without asking for their
rights.

* **Trust a repository**: **Trust…** on its row under Repositories. Patina
  explains what it means; **Trust** confirms. The row then shows **Trusted**.
* **Trust a signing key**: on the page of a signed plugin (About, under its
  key) **Trust this key…**, then **Trust**. Every plugin signed with this key
  is trusted, from any source (file, repository). The trusted keys are listed
  under Repositories.
* **Stop trusting** (one click) on the repository's row or the key ends it;
  the next install or update shows the review again. Removing a repository
  ends its trust too.

What a plugin from a trusted source gets: every right, server and channel its
manifest asks for, as far as the [system policy](policy.md#allowed-plugins-and-repositories)
allows them, except the ones you switched off for the installed version (they
stay off). The rights stay visible on its tile (with the pill **Trusted
source**) and on its page, where you can switch them off as always. Each such
install is in the Activity log, one line per right, "from trusted source …",
and a notice says the plugin is being installed.

What does not change: the repository's list is still verified with its pinned
key and every file against the list (size, SHA-256, signing key); a signature
still has to verify. The review is always shown when a plugin's signing key
changed or a signed plugin comes unsigned, and for plugins of an export file.
Plugins from repositories are always signed, so "trusted repository" never
means "unsigned plugin". The marks are saved in
`~/.config/patina/plugin-repos.toml` (`[[trusted_repo]]` with address and
key, `[[trusted_key]]`); they are not part of an export.

## The GitHub plugin

The official repository has the plugin **GitHub** (plugin API 3): an element in the header with the
pull request and the CI status of the branch in the active pane, such as `PR #12 open · CI passed`,
coloured by the CI state. Its tooltip shows the repository, the branch and the pull request's title.
It looks every three minutes; a click on the element or the palette command **GitHub: PR and CI
status** asks at once.

* It needs the rights `status`, `palette`, `network` (with the server `api.github.com`) and
  `pane.git`, which hands it the branch and the remote of the active pane from the
  [Git info](git-info.md). The review ticks them all.
* Without a token it works for public repositories (GitHub allows 60 requests an hour without
  one; the plugin makes at most 40). For private repositories, or more requests, enter a
  read-only GitHub token on its page: Patina keeps it in the system keyring and sends it only to
  `api.github.com`; the plugin never sees it, and it is never written to a log.
* It contacts only `api.github.com`, and sends it the repository path and the branch name of the
  active pane. The element's text holds only numbers and fixed words; text from GitHub (the pull
  request's title) appears only in the tooltip, on one line and cut.
* Only repositories on github.com (no GitHub Enterprise); a pull request is looked up in the
  remote's own repository, so one from a fork into another repository is not found; the CI
  status looks at the first 100 check runs.

## Writing plugins

The full guide for plugin authors (manifest, calls, rights, limits, signing, repositories) is the
[plugin documentation](https://chrweiss123.github.io/patina/docs/plugins/).
[examples/plugins](https://github.com/chrweiss123/patina/blob/main/examples/plugins/README.md) has
a small Rust SDK, `pack.sh` and six example plugins: `hosts-list` (a host source that also
suggests a rule), `send-selection` (sends the selection to the next pane), `alarm-feed` and
`alarm-hint` (fetch alarms with an API token and share them in a channel), `github` (see
above) and `alarm-list` (a template for real plugins with a sidebar in the free layout of
plugin API 5, a filter editor, a poll timer and the store; it also shows what plugin API 4
adds). alarm-list uses plugin API 5, the others API 3. `patina --check-plugin` checks a packed
plugin without installing it.
