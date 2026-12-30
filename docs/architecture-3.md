# Architecture of Patina 3.0

Patina 3.0 is a rebuild of the shell around the parts that stay. This page is the contract between
the building blocks. It is short on purpose: the types below are the public interface; the crates
may add more, but they do not change these without changing this page.

## Principles

- **No backward compatibility.** Plugin API, internal interfaces, file formats and user data of 2.x
  are not carried over. At the first start of 3.0 the old folders are renamed, never deleted:
  `~/.config/patina` → `~/.config/patina.vor-3.0`, the same for the state, data and cache folders.
  The user starts with defaults and can copy over what they want.
- **Kept as they are:** terminal emulation (alacritty_terminal), PTY and rendering, the relay
  cryptography, the WebAssembly sandbox (wasmtime), packages, repositories, the updater, signing,
  the CI frame.
- **One way to do each thing.** An action is a command with an id. A setting is an entry of the
  schema. A right is asked from the rights engine. A text is a Fluent message. A colour is a token.
  A host is an entry of the inventory.
- **Security first.** Every dock point (below) has a right of its own. The strictest rule wins.
  Plugins and Lua scripts see only what a right gives them, and every decision can be logged.
- **KISS.** Pure data crates without the GUI, tested alone. The GUI crate (`patina`) only draws and wires.

## Crates

The workspace gets a `crates/` folder. All new crates are small, depend only on `serde` and each
other, and know nothing about iced. The arrows mean "depends on".

```
patina-ids        ids shared by all crates (PaneId, CommandId, ModuleId, ...)
patina-when       `when` expressions and the context they read          
patina-tokens     design tokens (colours, spacing, radii, type, light/dark)
patina-fluent     Fluent catalogues per module and per plugin, fallback chain
patina-layout     the layout tree: windows, tabs, splits, docks            -> ids
patina-commands   command registry, key bindings with contexts, conflicts  -> ids, when   (rights come in through the `RightCheck` trait)
patina-events     typed event bus                                          -> ids
patina-rights     the one rights engine                                    -> ids
patina-settings   the settings schema, values, validation, search          -> ids, rights, when
patina-inventory  the host inventory (tags, groups, ssh_config import)     -> ids
patina-docks      the dock points: what a module or plugin may contribute  -> ids, layout, commands, settings, tokens, when
patina-modules    module manifests, the registry, switching on and off     -> ids, docks, commands, settings, rights  (+ the adapter from the rights engine)
patina-plugin-host  WebAssembly components (WIT) and Lua in one sandbox    -> modules, docks, rights, events, commands
patina           the GUI (iced), the terminal, the built-in modules, the wiring
```

`patina` (the application) owns everything that needs iced, the PTY, the network or the file
system. The crates above are pure: data in, data out, no threads of their own, no I/O except
where named (`patina-plugin-host` runs the sandbox).

Naming: files, ids and keys are ASCII. Ids are lower-case words joined by `.` (`pane.split.right`),
modules own the first word (`ai.ask`, `secrets.lock`). Plugin ids come from the manifest.

## patina-ids

```rust
pub struct PaneId(pub u64);        // stable for the life of a pane, never reused in a session
pub struct TabId(pub u64);         // a tab page
pub struct DockId(pub u8);         // Dock::Left = 0, Dock::Right = 1
pub struct ViewId(pub String);     // a dock view: "<owner>.<name>", e.g. "files.tree"
pub struct CommandId(pub String);  // "pane.split.right", "ai.ask", "plugin.alarm-list.refresh"
pub struct ModuleId(pub String);   // built-in "ai", "files", ...; a plugin is "plugin.<id>"
pub struct PluginId(pub String);
pub struct HostKey(pub String);    // the key of an inventory entry
pub struct Right(pub String);      // "net.fetch", "dock.sidebar"; the logic is in patina-rights
pub struct PaneKind(pub String);   // "terminal", "preview", "plugin.alarm-list.board", ...
pub struct MsgRef(pub String);     // the id of a Fluent message of the owner module, never display text
```

All are `Clone, Eq, Ord, Hash, Debug, Serialize, Deserialize`; string ids validate on `parse` (ASCII, `[a-z0-9._-]`).

## patina-when

`When` is the parsed expression (`pane.is_ssh && module.ai.enabled`, `focus == "terminal"`), `Context` the set of
keys it reads (see `patina-commands` below); both live here so that commands, settings and dock points share them.

Grammar: keys with dots and dashes, `"text"` and `true`/`false` literals, `==`, `!=`, `!`, `&&`, `||`, parentheses
(`&&` binds tighter than `||`). A bare key is true for `true` and for non-empty text; an unknown key is `false` / empty
text. Source at most 1024 bytes, nesting at most 32. `may_overlap` is false only if, along an `&&` chain (checked per
`||` branch), both sides hold `key == literal` for the same key with different literals. `When` serialises as its source text.

## patina-tokens

Colours are named, never written as numbers outside this crate.

```rust
pub enum Mode { Dark, Light }
pub struct Tokens { pub mode: Mode, pub color: ColorTokens, pub space: Space, pub radius: Radius, pub font: Font }
pub struct Rgba { pub r: u8, pub g: u8, pub b: u8, pub a: u8 }
pub struct ColorTokens { // every field is also reachable by name, see `Tokens::color_named`
    pub bg: Rgba, pub surface: Rgba, pub surface_raised: Rgba, pub border: Rgba,
    pub text: Rgba, pub text_muted: Rgba, pub accent: Rgba, pub on_accent: Rgba,
    pub success: Rgba, pub info: Rgba,
    pub yellow: Rgba, pub orange: Rgba, pub red: Rgba, pub purple: Rgba,   // severity colours of the mockups
    // each colour also has a `*_bg` (a fill, opaque) and `*_text` (on that fill) variant
}
pub struct Space { pub xxs: f32, pub xs: f32, pub s: f32, pub m: f32, pub l: f32, pub xl: f32, pub xxl: f32 }
pub struct Radius { pub s: f32, pub m: f32, pub l: f32, pub xl: f32, pub pill: f32 }
pub struct Font { pub ui_size: f32, pub small: f32, pub mono_size: f32, pub line_height: f32 }
impl Tokens {
    pub fn dark() -> Self; pub fn light() -> Self;
    pub fn color_named(&self, name: &str) -> Option<Rgba>;   // "accent", "red_bg", ... (what plugins use)
    pub fn space_named(&self, name: &str) -> Option<f32>;    // "xs" ... "xl"
    pub fn radius_named(&self, name: &str) -> Option<f32>;   // "s", "m", "l", "pill"
    pub fn for_mode(mode: Mode) -> Self;
}
```

The GUI turns `Tokens` into iced values in one place (`src/tokens_iced.rs`). The existing
colour schemes of the terminal stay as they are (they colour the terminal text, not the chrome).
Plugins can only name a token (`"red"`, `"red_bg"`), never give RGB.
Besides the fields above `ColorTokens` has `pane`, `pane_header`, `selected`, `border_strong`, `scrim` and `shadow` (the GUI sets their alpha) and the `*_bg`/`*_text`
pairs for `accent`, `success`, `info`, `yellow`, `orange`, `red`, `purple` (`ColorTokens::NAMES` lists all, `named` reads one).
All tokens are opaque (`a == 255`); `Rgba` has `hex`, `to_hex`, `luminance` and `contrast` (WCAG). The dark set is read
off the mockups, the light set keeps the roles; tests hold the contrast (text 4.5, muted text 3, text on a fill 4.5).

## patina-fluent

```rust
pub struct Catalog { /* locales x modules */ }
pub struct Locale(pub String);   // "en", "de"
impl Catalog {
    pub fn new(fallback: Locale) -> Self;
    pub fn add(&mut self, module: &ModuleId, locale: &Locale, ftl: &str) -> Result<(), Vec<FtlError>>;
    pub fn add_static(&mut self, module: &ModuleId, locale: &Locale, ftl: &'static str) -> Result<(), Vec<FtlError>>; // parsed on first use
    pub fn remove_module(&mut self, module: &ModuleId);
    pub fn tr(&self, locale: &Locale, module: &ModuleId, id: &str, args: &Args) -> String;
    pub fn has(&self, module: &ModuleId, id: &str) -> bool;
    pub fn missing(&self, module: &ModuleId, locale: &Locale) -> Vec<String>; // ids of en that de lacks
}
pub struct Args(/* name -> text | number */);
```

- One `.ftl` file per module and language: `src/modules/<name>/locales/en.ftl`, `de.ftl`
  (embedded with `include_str!`). A plugin brings `l10n/en.ftl`, `l10n/de.ftl` in its package.
- Fallback chain: the chosen language → `en` → the message id itself (never empty).
- A test per module checks that `de` has every id of `en` (the central table counters of 2.x go away).
- Fluent is the only translation mechanism; values are never built by string concatenation.
- `Args` is a builder: `Args::new().text("name", "x").number("n", 2.0)`. An id may name an attribute (`save.tooltip`).
  `add` refuses a bad file with `Vec<FtlError>` (message, line) and changes nothing; bidi isolation marks are off.
  `add_static(module, locale, ftl: &'static str)` is `add` for the built-in files: only the tag is checked at once and the file is
  parsed when it is first asked for (a language nobody reads is never parsed; a bad one gives the id, so a test adds every built-in file with `add`).
- Hostile files: at most 128 KiB, 4096 entries, 64 `{`/`(` per entry; a result is cut at 64 KiB.

## patina-layout

A window holds tab pages; a page holds a tree; two docks hold stacked views.

```rust
pub struct Window { pub pages: Vec<Page>, pub active: usize, pub left: Dock, pub right: Dock,
                    pub next_pane: u64, pub next_tab: u64 }          // counters: ids are never reused
pub struct Page { pub id: TabId, pub title: Option<String>, pub root: Node, pub focus: PaneId, pub zoom: Option<PaneId> }
pub enum Node {
    Leaf(Leaf),
    Split { axis: Axis, parts: Vec<Part> },        // >= 2 parts; weights are relative, kept normalized (sum 1, none below MIN_SHARE)
    Stack { items: Vec<Node>, active: usize },     // tabs inside a pane area ("a plugin pane as a tab")
}
pub struct Part { pub weight: f32, pub node: Node }
pub struct Leaf { pub id: PaneId, pub kind: PaneKind, pub state: serde_json::Value } // state is owned by the kind
pub enum Axis { Horizontal, Vertical }             // as in 2.x: Vertical = parts side by side, Horizontal = on top of each other
pub struct Dock { pub visible: bool, pub width: f32, pub views: Vec<ViewId>, pub active: usize }
pub enum Dir { Left, Right, Up, Down }
pub enum Edge { Left, Right, Top, Bottom, Into }   // where a pane or view is dropped

impl Window {
    pub fn new(leaf: Leaf) -> Window;  pub fn new_leaf(&mut self, kind: PaneKind) -> Leaf;   // fresh pane id
    pub fn split(&mut self, pane: PaneId, axis: Axis, new: Leaf, after: bool) -> Result<(), LayoutError>;
    pub fn close(&mut self, pane: PaneId) -> Result<Option<Leaf>, LayoutError>; // collapses; the last pane of a page closes the page
    pub fn move_pane(&mut self, pane: PaneId, target: PaneId, edge: Edge) -> Result<(), LayoutError>; // one page; Into = stack
    pub fn swap(&mut self, a: PaneId, b: PaneId) -> Result<(), LayoutError>;
    pub fn resize(&mut self, path: &[usize], index: usize, delta: f32) -> Result<(), LayoutError>;  // active page; shares stay >= min
    pub fn equalize(&mut self, page: TabId) -> Result<(), LayoutError>;
    pub fn set_focus(&mut self, pane: PaneId) -> Result<(), LayoutError>;   pub fn toggle_zoom(&mut self, pane: PaneId) -> Result<bool, LayoutError>;
    pub fn focus_dir(&self, from: PaneId, dir: Dir, geometry: &Geometry) -> Option<PaneId>;
    pub fn dock_view(&mut self, view: ViewId, dock: DockId, at: usize) -> Result<(), LayoutError>;  // undock_view removes from both
    pub fn view_to_pane(&mut self, view: &ViewId, kind: PaneKind, page: TabId, edge: Edge) -> Result<PaneId, LayoutError>;
    pub fn panes(&self) -> impl Iterator<Item = &Leaf>;
    pub fn geometry(&self, page: TabId, area: Size) -> Geometry;        // panes, dividers and stacks as rectangles, tiling the area
    pub fn validate(&self) -> Result<(), LayoutError>;                  // ids unique, weights positive, indexes in range, limits
    // pages: add_page, close_page, move_page, set_active, activate_pane; docks: dock_activate, set_dock_visible, set_dock_width
}
impl Window { pub fn to_json(&self) -> String; pub fn from_json(s: &str) -> Result<Window, LayoutError>; }  // Page has the same pair
```

A failed operation changes nothing. `close` gives the room to the neighbour and the focus to its first pane; the last pane of a page
closes the page, the last pane of the last page is refused (`LayoutError::LastPane`). `split` and `move_pane` end the zoom, `close` of
the zoomed pane too. Limits: 4096 nodes, 32 levels, 256 pages, 64 KiB state per pane. See [The layout tree](layout-tree.md).

Sessions and saved layouts are `Window` values (or a `Page` for a layout of one tab), written as
JSON with `{"format": 1}`. Split panes work as before: terminals in any mix with other kinds. The
GUI draws a `Node` with a split widget (drag handles, 4 px hit area, snap by double click) and
a stack widget; the terminal pane keeps using the existing terminal widget.

## patina-commands

```rust
pub struct Command {
    pub id: CommandId, pub owner: ModuleId,
    pub title: MsgRef,                // a Fluent id of the owner
    pub category: &'static str,       // "pane", "ai", ... for the palette
    pub args: Vec<ArgSpec>,           // typed arguments (text, number, host, choice); empty for most
    pub when: When,                   // where it is offered at all (context, see below)
    pub right: Option<Right>,         // a right needed to run it from a plugin, Lua, AI or a script (never asked of the user)
    pub repeats: bool,                // a held shortcut repeats it (focus, tab, zoom); everything else acts once per press
}
pub struct Registry { /* ... */ }
impl Registry {
    pub fn register(&mut self, c: Command) -> Result<(), RegistryError>;   // id unique
    pub fn remove_owner(&mut self, owner: &ModuleId);
    // An id starts with its owner (`ai.ask` is owned by `ai`). The owner `core` (CORE_OWNER) is the
    // shell itself: it may register any id except one under `plugin.`.
    pub fn set_owner_enabled(&mut self, owner: &ModuleId, on: bool);        // off: known, but neither offered nor run
    pub fn owners(&self) -> BTreeSet<ModuleId>;
    pub fn visible(&self, ctx: &Context) -> Vec<&Command>;                 // menus and palette use this
    pub fn resolve(&self, id: &CommandId, ctx: &Context) -> Result<&Command, RunError>; // known, enabled, `when` true
    // what runs before every Executor call, whoever the caller is; the order is on purpose
    pub fn authorize(&self, id: &CommandId, args: &Args, ctx: &Context, caller: &Caller, rights: &dyn RightCheck) -> Result<&Command, RunError>;
}
// The one entry for running a command. Menu, palette, context menu, shortcut, plugin, Lua, AI, script all call it.
pub trait Executor { fn execute(&mut self, id: &CommandId, args: &Args, caller: Caller) -> Result<Outcome, RunError>; }
pub enum Caller { User, Plugin(PluginId), Lua(PluginId), Ai, Script(String), Remote }
pub trait RightCheck { fn allowed(&self, caller: &Caller, right: &Right) -> bool; }   // also for `Fn(&Caller, &Right) -> bool`; `NoRights` allows nothing
pub enum RunError { Unknown(CommandId), Disabled(CommandId), Denied(CommandId, Right), NotApplicable(CommandId), BadArgs(CommandId, ArgError), Failed(CommandId, String) }

pub struct Chord { /* ctrl, alt, shift, key */ }  // text form as today: "ctrl+shift+t"
pub struct Binding { pub chord: Chord, pub command: CommandId, pub args: Args, pub when: When, pub source: Source }
pub enum Source { Default, User, Plugin(PluginId) }
pub struct Keymap { /* ... */ }
impl Keymap {
    pub fn lookup(&self, chord: &Chord, ctx: &Context) -> Lookup;          // Run(cmd, args) | None | Ambiguous(Vec<...>)
    pub fn conflicts(&self) -> Vec<Conflict>;                              // same chord, overlapping `when`; shown in settings
    pub fn rebind(&mut self, command: &CommandId, chord: Option<Chord>) -> Result<(), BindError>; // reserved chords refused
}
// `when`: a tiny expression over context keys: `pane.kind == "ssh" && module.ai.enabled`
pub struct When(/* parsed */);
impl When { pub fn parse(s: &str) -> Result<When, WhenError>; pub fn eval(&self, ctx: &Context) -> bool; pub fn may_overlap(&self, other: &When) -> bool; }
pub struct Context { /* pane.kind, pane.is_ssh, pane.host, focus ("terminal"|"input"|"sidebar"|"settings"), selection (bool), module.<id>.enabled, os ... */ }
```

Rules of the registry:

- **Name space.** A command id is the owner's id or starts with `<owner>.`; `register` refuses anything else
  (`RegistryError::NotOwned`), so only the owner of `pane` can register `pane.close`, and `plugin.alarm-list` owns
  `plugin.alarm-list.*`. Further refusals: duplicate id, bad id, unsound `ArgSpec`s, limits (8192 commands, 512 per owner).
- **`authorize` order:** known, owner enabled, then the right (asked of every caller but the user), then `when`, then the arguments.
  A caller without the right learns nothing about the context or the arguments. `Denied` names the right.
- `RunError` does not carry the `Caller`: the executor knows it. A switched-off owner gives `Disabled`, not `Unknown`.
- `Keymap::lookup` follows the user over plugin over default, and only where a higher binding's `when` applies; two bindings of
  one source with different targets are `Lookup::Ambiguous`. `lookup_in(registry, ..)` ignores commands the registry cannot
  resolve. `rebind(command, None)` removes the shortcut; the user's changes are the `[keys]` table (`user_overrides`,
  `apply_overrides`). Limits: 4096 bindings.

The reserved-chord rules of 2.x (no bare letters, Ctrl+letter stays with the terminal, Escape and
Enter) move over unchanged. Default bindings are data in each module (`bindings.toml`-like
tables in code), the user's changes are a list of `Binding` with `source: User`. The command palette,
the menus, the context menu, the shortcut list in the settings and the plugin API read from the
registry; no `match` over action names remains in the menus.

## patina-events

```rust
pub enum Event {
    PaneOpened { pane: PaneId, kind: PaneKind },   PaneClosed { pane: PaneId },
    FocusChanged { pane: Option<PaneId> },         TitleChanged { pane: PaneId },
    HostConnected { pane: PaneId, host: HostKey }, HostDisconnected { pane: PaneId, host: HostKey },
    BlockFinished { pane: PaneId, block: u64, exit: Option<i32>, millis: u64 },  // OSC 133 D
    CwdChanged { pane: PaneId, cwd: String },                                    // OSC 7
    PromptMark { pane: PaneId, mark: PromptMark },                               // OSC 133 A/B/C
    Output { pane: PaneId, bytes: u32 },           // that output arrived; the text itself needs the read right
    SettingChanged { key: String },                ModuleToggled { module: ModuleId, on: bool },
    // ...extended by modules through Event::Custom { name, data }
}
pub struct Bus { /* a queue; the app drains it on the UI thread */ }
impl Bus {
    pub fn publish(&mut self, e: Event);                                    // an event that breaks a bound is dropped and counted
    pub fn try_publish(&mut self, e: Event) -> Result<(), EventError>;      // the same, says why
    pub fn subscribe(&mut self, who: Subscriber, filter: Filter) -> Result<SubId, BusError>;  // Subscriber: Module | Plugin | Lua; bounded overall and per owner
    pub fn subscribe_with(&mut self, who: Subscriber, filter: Filter, capacity: usize) -> Result<SubId, BusError>;
    pub fn unsubscribe(&mut self, id: SubId) -> bool;
    pub fn unsubscribe_owner(&mut self, who: &Subscriber);
    pub fn drain(&mut self, deliver: &mut dyn FnMut(&Subscriber, &Event));
}
```

Delivery to a plugin or Lua script goes through the rights engine (`events.<kind>`); `Output` never
carries text. Events are copied data; a slow subscriber never blocks the terminal (bounded
queue per subscriber, the oldest are dropped and counted).

## patina-rights

One engine for plugins, Lua, the AI, script access to secrets, relay roles and `policy.toml`.

```rust
pub struct Right(pub String);                 // defined in patina-ids; "net.fetch", "pane.read", "dock.sidebar", "secrets.read", "ai.agent.act", ...
pub enum Subject { User, Plugin(PluginId), Lua(PluginId), Ai { agent: String }, Script { name: String }, Relay { role: String } }
pub enum Level { Allow, Ask, AskEach, Deny }  // ordered by strictness: the larger one wins
pub struct Request { pub subject: Subject, pub right: Right, pub resource: Option<String>, pub why: Option<String> }
pub enum Decision { Allow, Deny(Reason), Ask(Prompt) }
pub struct Engine { /* grants, policy, log */ }
impl Engine {
    pub fn decide(&self, r: &Request) -> Decision;     // pure: policy and grants and defaults, the strictest wins
    pub fn check(&mut self, r: &Request, now: u64) -> Decision;   // `decide` for use: logs it and consumes a `Once` grant
    pub fn grant(&mut self, subject: &Subject, right: &Right, level: Level, scope: Scope) -> Result<(), GrantError>; // from the user's answer
    pub fn grant_with(&mut self, who: Who, right: &Right, resource: Option<String>, grant: Grant) -> Result<(), GrantError>; // a whole kind, one resource, an end time
    pub fn revoke(&mut self, who: &Who, right: &Right, resource: Option<&str>);
    pub fn load_policy(&mut self, p: Policy);          // policy.toml: deny lists, level ceilings, locked rights
    pub fn log(&self) -> &[Audit];                     // who, what, resource, decision, time; the app writes it to disk
}
pub struct Policy {
    pub deny: Vec<RightPattern>, pub ceiling: Vec<(RightPattern, Level)>, pub lock: Vec<RightPattern>,
    pub only: Vec<(RightPattern, Vec<String>)>,    // resources a right may be used on (hosts, providers, relays); a request without a resource is refused
    pub never: Vec<(RightPattern, Vec<String>)>,   // resources it is never used on
}
```

- A **right pattern** can end in `.*` (`dock.*`). The most specific ceiling counts (an exact id can lift `dock.*`); of equal ones the stricter.
- `only` and `never` hold resource patterns (`resource_matches`); with no matching `only` entry anything goes, an empty list allows nothing.
- `grant` and `grant_with` refuse an unknown right, a locked right, a right the catalogue never gives that kind of subject, and a
  `Once` grant that is not `Allow` (`GrantError`). `Once` is consumed by `check`, `Session` ends with `end_session`, `Always` is stored by the
  app (`persistent_grants`, `restore_grants`, which skips what it may not trust).
- The data channels have two rights: `data.channel.publish` (powerful) and `data.channel.read`; the channel is the resource.
- Event rights are `events.<kind>` (`EventKind::right_name`); `commands.invoke` is the right to run commands by id (resource: the command id).
- **Strictest wins**: policy `deny` beats any grant; a ceiling caps a grant; `lock` means the user cannot change it in the UI.
- `Ask` makes the GUI show a prompt (once, per session, always) and call `grant` with the answer.
  A subject that cannot be asked (Script, Relay) gets `Deny` instead of `Ask`.
- The audit log has a size limit and never holds secret values (resource names only).
- The existing keys of `policy.toml` (2.x) map to rights in this engine; the file format changes
  (3.0 has no compatibility) to one `[rights]` section plus the few non-right keys.

## patina-settings

```rust
pub struct Schema { pub sections: Vec<Section> }
pub struct Section { pub id: String, pub owner: ModuleId, pub title: MsgRef, pub items: Vec<Item>, pub order: u32 }
pub struct Item {
    pub key: String,                  // "terminal.font_size" (dotted, unique)
    pub title: MsgRef, pub help: Option<MsgRef>,
    pub kind: Kind, pub default: Value, pub when: When,       // `when`: shown only if
    pub restart: bool, pub lock: Option<Right>,               // lock: a policy can pin it
}
pub enum Kind { Bool, Int { min: i64, max: i64, step: i64 }, Float { min: f64, max: f64, step: f64 }, Text { secret: bool, multiline: bool },
                Choice(Vec<Choice>), List(Box<Kind>), Color, Chord, Path, Custom(ViewId) }
pub enum Value { Bool(bool), Int(i64), Float(f64), Text(String), List(Vec<Value>) }
pub struct Choice { pub value: String, pub title: MsgRef }
pub struct Store { /* values over defaults */ }
impl Store {
    pub fn new(schema: &Schema) -> Store;                 // everything at its default
    pub fn get(&self, key: &str) -> &Value;               // pinned, else the user's, else the default
    pub fn set(&mut self, schema: &Schema, key: &str, v: Value) -> Result<(), Invalid>; // validates kind and bounds
    pub fn reset(&mut self, key: &str);                   pub fn is_default(&self, key: &str) -> bool;
    pub fn take_changes(&mut self) -> Vec<String>;        // keys changed since the last call: the app saves
    pub fn pin(&mut self, schema: &Schema, key: &str, v: Value) -> Result<(), Invalid>; // a policy pins an item with a `lock`
    pub fn sync(&mut self, schema: &Schema) -> Vec<Issue>; // a module was switched on or off
    pub fn search(schema: &Schema, catalog: &dyn Titles, query: &str) -> Vec<Hit>;   // titles, help, keys; case and accents ignored
    pub fn to_toml(&self) -> String;                      // only non-default values, never a secret, never a pinned value
    pub fn from_toml(schema: &Schema, s: &str) -> (Store, Vec<Issue>); // unknown keys are issues and are kept, never lost silently
}
pub trait Titles { fn text(&self, owner: &ModuleId, id: &MsgRef) -> String; }  // the localized text; the crate needs no Fluent
```

`Schema::builder().section(..).build()` checks duplicate keys and sections, a key that is the start of another
(`a.b` and `a.b.c`), bounds, defaults inside their kind and bounds. The file holds `terminal.font_size` as
`font_size` in the table `[terminal]` (a small TOML subset, read with hard limits: 1 MiB, 100 issues).
Secret text items are never written or read.

The settings window is generated from the schema (sidebar of sections, search, reset per item,
a notice when a policy locks an item). The window is resizable (min 640x440, remembers its size).
A module or plugin adds a `Section` when it is enabled and removes it when it is switched off.
`Custom(ViewId)` lets a module draw a special editor (the hosts table) inside the generated page.

## patina-inventory

```rust
pub struct Host { pub key: HostKey, pub name: String, pub hostname: String, pub user: Option<String>, pub port: Option<u16>,
                  pub tags: BTreeSet<String>, pub groups: BTreeSet<String>, pub source: Source, pub meta: BTreeMap<String, String> }
pub enum Source { SshConfig { file: String, line: u32 }, Manual, Module(ModuleId) }
pub struct Inventory { /* hosts, manual tags and groups by host name */ }
impl Inventory {
    pub fn from_ssh_config(text: &str, file: &str) -> (Vec<Host>, Vec<ParseIssue>);  // Host blocks, patterns skipped, `# patina: tags a,b group x` comments
    pub fn parse_ssh_config(text: &str, file: &str) -> SshConfig;                     // the same plus `patterns: Vec<PatternBlock>` and `includes: Vec<IncludeRequest>` (the app reads those files; no file access here)
    pub fn replace_source(&mut self, source: &Source, hosts: Vec<Host>) -> Vec<HostKey>; // re-import without losing manual tags; returns the refused keys
    pub fn add(&mut self, host: Host) -> Result<(), HostError>;  pub fn remove(&mut self, key: &HostKey) -> Option<Host>;
    pub fn tag(&mut self, key: &HostKey, tag: &str) -> bool;     // also group, untag, ungroup; kept by host name over re-imports
    pub fn by_tag(&self, t: &str) -> Vec<&Host>;  pub fn by_group(&self, g: &str) -> Vec<&Host>;
    pub fn find(&self, query: &str) -> Vec<&Host>;                                     // quick connect: exact, prefix, word, inside, subsequence over name, hostname, tags, groups
    pub fn matching(&self, pattern: &str) -> Vec<&Host>;                               // glob (`*` `?`, `!` negation, several patterns) over name and hostname
}
```

Every host passes `Host::validate` before it is stored (names are safe as arguments of ssh: no leading `-`, no
spaces, `@`, quotes; ports 1 to 65535). The reader has limits (16 MiB, 8 KiB per line, 200 000 hosts, 100 issues).

Quick connect, broadcast selections, classification, live protection, connection checks and the
documentation links all ask the inventory instead of keeping lists of their own.

## patina-docks

What a module or plugin may add. Each kind is one **dock point** and one right (`dock.<point>`).
Contributions are data; the GUI draws them. A plugin's content is a `View` tree (the free layout
of plugin API 5, now the render core for all dock points) with width and pane size given by Patina.

| # | Dock point | Right | Looks like (mockup 1) |
|---|---|---|---|
| 1 | `sidebar` view | `dock.sidebar` | left/right dock, stacked tabs, drag handle |
| 2 | `pane_type` | `dock.pane` | a whole pane or tab, optional embedded terminal (mockup 2) |
| 3 | `pane_header` item | `dock.pane.header` | fields, badges, buttons above a terminal pane |
| 4 | `pane_footer` item | `dock.pane.footer` | the same below it |
| 5 | `mark` | `dock.mark` | a dotted/coloured mark on text in the terminal |
| 6 | `hover_card` | `dock.hover` | card with text and buttons, from a mark or a link |
| 7 | `context_menu` item | `dock.menu` | entries in the pane context menu |
| 8 | `command` + `binding` | `dock.command` | palette and shortcuts |
| 9 | `top_bar` item | `dock.topbar` | the head bar (counter, CPU/RAM, relay state) |
| 10 | `status_bar` item | `dock.statusbar` | the bottom bar |
| 11 | `settings` section | `dock.settings` | a page in the settings window |
| 12 | `data` channel / events | `data.channel.*`, `events.*` | named channels between modules and plugins |

```rust
pub struct Contributions {
    pub views: Vec<SidebarView>, pub pane_types: Vec<PaneType>, pub header_items: Vec<BarItem>, pub footer_items: Vec<BarItem>,
    pub marks: Vec<MarkRule>, pub hovers: Vec<HoverCard>, pub menu: Vec<MenuItem>, pub commands: Vec<Command>, pub bindings: Vec<Binding>,
    pub top_items: Vec<BarItem>, pub status_items: Vec<BarItem>, pub settings: Vec<Section>,
}
pub struct SidebarView { pub id: ViewId, pub title: MsgRef, pub icon: Option<String>, pub default_dock: DockId, pub min_width: f32 }
pub struct PaneType { pub kind: PaneKind, pub title: MsgRef, pub embeds_terminal: bool, pub opens_with: Option<CommandId> }
pub struct BarItem { pub id: String, pub bar: Bar, pub title: MsgRef, pub applies: When, pub default_on: bool, pub order: i32,
                     pub content: ItemContent }             // Text/Badge{text, color}/Button{label, command}/Counter{label, channel}/View(ViewId)
pub enum Bar { PaneHeader, PaneFooter, TopBar, StatusBar }
pub struct MarkRule { pub id: String, pub pattern: MarkPattern /* regex-automata, linear time */, pub style: MarkStyle /* tokens only */, pub hover: Option<String>, pub applies: When }
pub struct HoverCard { pub id: String, pub title: MsgRef, pub body: Vec<Line>, pub buttons: Vec<(MsgRef, CommandId)> }
pub struct Line { pub text: MsgRef, pub color: Option<String> }       // the marked text is passed to the message as the argument `match`
pub struct MarkStyle { pub color: Option<String>, pub fill: Option<String>, pub underline: Underline /* None | Dotted | Solid */ }  // token names
pub struct MenuItem { pub id: String, pub title: MsgRef, pub command: CommandId, pub applies: When, pub group: MenuGroup }
pub enum MenuGroup { Selection, Pane, Tools, Other }
pub struct BarLayout { pub top: Vec<ItemRef>, pub pane_header: Vec<ItemRef>, pub pane_footer: Vec<ItemRef>, pub status: Vec<ItemRef>,
                       pub removed: Vec<ItemRef> } // the user's order (customise mode); `removed`: default-on items the user took out
pub struct ItemRef { pub owner: ModuleId, pub item: String }
// what the enabled modules add, merged in a fixed order (modules by id, bar items by (order, owner, id)); lives in patina-docks
pub struct ActiveContributions { pub views: Vec<Owned<SidebarView>>, /* ... one list per dock point ... */ pub denied: Vec<(ModuleId, DockPoint)> }
impl ActiveContributions {
    pub fn build<'a>(parts: impl IntoIterator<Item = (&'a ModuleId, &'a Contributions)>) -> Self;
    pub fn visible_items(&self, bar: Bar, layout: &BarLayout, ctx: &Context) -> Vec<&Owned<BarItem>>;  // user's order, `applies` true
    pub fn keys(&self) -> BTreeSet<ContribKey>;       // for `ActiveDiff::between(old, new)`: what appeared, what went
}
impl BarLayout { pub fn resolve(&self, active: &ActiveContributions) -> Resolved; /* + defaults, insert, move_item, remove, reset, validate, to_json, from_json */ }
// the glue into the other crates (patina-docks)
pub fn apply_commands(active: &ActiveContributions, reg: &mut commands::Registry, keymap: &mut Keymap) -> Result<(), Vec<ApplyError>>;
pub fn schema_of(active: &ActiveContributions) -> Result<Schema, Vec<SchemaError>>;
```

`Command`, `Binding` and `Section` in `Contributions` are the types of `patina-commands` and `patina-settings`, not copies.
`Contributions::validate(owner)` checks every id is valid and owned (a global id, a command or a pane kind, is `<owner>` or
`<owner>.<name>`; bar items, marks, hovers and menu entries have ids local to the owner), texts are message ids, colours are
token names, `when` expressions parse, a bar item is in the list of its bar, a mark's hover card exists, a binding runs a command
of its owner and has `Source::Default` (the source of a plugin's binding is set by `apply_commands`), every item key of a
settings section starts with the owner's name space, and the counts stay inside `limits`.

`apply_commands` makes the registry and the keymap show exactly the active modules: the commands of an active owner are registered
anew, every other owner known to the registry is switched off (its commands stay known, so a caller hears "switched off"), and
all default and plugin bindings of the keymap are replaced by the active ones (a plugin module's get `Source::Plugin`); the
user's own bindings stay. Register nothing by hand next to it. Problems (a reserved chord, a full registry) do not stop the rest.
`schema_of` builds the settings schema of the enabled modules in one go (two modules using one key is an error).

A pane header item can apply to "all ssh panes" (`applies = pane.is_ssh`). A mark rule has a
pattern budget (linear-time engine, length and count limits per screen). Hover cards and context
menu entries never run code: a button names a command, and the command goes through the rights
check of its caller.

## patina-modules

```rust
pub struct ModuleManifest { pub id: ModuleId, pub title: MsgRef, pub summary: MsgRef, pub default_on: bool,
                            pub contributes: Contributions, pub needs: Vec<ModuleId>, pub kind: Kind /* Builtin | Plugin */ }
pub trait Module { fn manifest(&self) -> ModuleManifest; fn on_enable(&mut self, host: &mut dyn ModuleHost); fn on_disable(&mut self, host: &mut dyn ModuleHost); }
pub struct Registry { /* manifests, enabled set */ }
impl Registry {
    pub fn add(&mut self, m: ModuleManifest) -> Result<(), ModuleError>;
    pub fn set_enabled(&mut self, id: &ModuleId, on: bool) -> Result<Switched, ModuleError>;
    pub fn active(&self) -> ActiveContributions;       // only what enabled modules add; menus, palette, bars read this
    pub fn is_enabled(&self, id: &ModuleId) -> bool;
    pub fn remove(&mut self, id: &ModuleId) -> Result<Switched, ModuleError>;   // a plugin that is uninstalled
    pub fn enable_defaults(&mut self) -> Switched;     // the built-in `default_on` modules, needs first
    pub fn refresh(&mut self) -> ActiveDiff;           // after the user granted or took back a right
    pub fn dependants(&self, id: &ModuleId) -> Vec<ModuleId>;
}
pub struct Switched { pub switched: Vec<ModuleId>, pub diff: ActiveDiff }  // `switched`: hook order, dependants first when going off, the module last
pub type RightCheck = Box<dyn Fn(&ModuleId, &Right) -> bool + Send + Sync>;   // `Registry::new(check)`: may a plugin module use this dock point?
// patina-modules also holds the adapters from the rights engine
pub struct EngineRights<'a>(pub &'a Engine);       // `commands::RightCheck`: only `Decision::Allow` passes, an `Ask` is refused
pub fn dock_rights(engine: Arc<Mutex<Engine>>) -> RightCheck;   // `plugin.<id>` is the plugin `<id>`; built-ins are never asked
pub fn subject_of(caller: &Caller) -> Subject;      // `Remote` is the relay role `viewer`, `Ai` the agent `ai`
```

- **No auto-enable.** Switching a module on needs the modules it `needs` to be on already (`ModuleError::NeedsOff` names them);
  the registry never turns one on by itself. Switching off turns the modules that need it off first and reports them.
- A module id is a plain word for a built-in and `plugin.<id>` for a plugin; no id may be the dotted prefix of another module's
  (they would own the same ids). `add` validates the contributions (`Contributions::validate`) and refuses a cycle of `needs`; a need
  that is not registered yet is allowed, but the module cannot be switched on before.
- A plugin module gets only the dock points whose right `check` grants; the rest is listed in `ActiveContributions::denied`.
- The registry never calls `Module`: the app runs `on_enable`/`on_disable` for `Switched::switched`, in that order.

A module that is switched off disappears from menus, palette, bars, settings and shortcuts, its
background work stops, and its stored data stays. The built-in features of 2.x become modules
(see the plan below); plugins are modules of `kind: Plugin` and appear on the same page.

## Plugin API 7 (patina-plugin-host)

- The interface is a **WIT** package `patina:plugin@7.0.0` (`wit/`): a world `plugin` exports
  `init`, `on-event`, `on-command`, `view(id, size) -> tree`, `pane(id, size) -> tree`, `marks(text) -> list<mark>`,
  `hover(id, ctx) -> card`, `settings-changed`; it imports `host` (log, fetch, store, secrets, panes, commands,
  events, toast, clipboard ...), each import behind a right. A recursive `tree` is a flat list of
  nodes with child indexes (WIT has no recursive types); it maps one to one to the free layout of
  plugin API 5 (`src/plugin/layout`).
- **Lua** scripts run in the same host with the same imports as tables and the same rights.
  The interpreter is memory-safe or locked down: no `io`, `os`, `debug`, `package`, `load` of
  bytecode, no `require` outside the plugin's own files; instruction and memory limits as for WASM; a
  separate thread and queue per script.
- Each call has fuel, a memory limit and a wall-clock limit (as in 2.x); a trap ends the call, never the app.
- A plugin package has `plugin.toml` (api = 7, rights asked, dock points used), the component or
  `.lua` files, `l10n/*.ftl`. `pack`, `sign`, `index` and `verify` of `--plugin-tool` work on API 7.
- Repositories, signatures, trust and the updater of plugins stay as in 2.x.

## Built-in features as modules

Each feature gets `src/modules/<name>/` with `module.rs` (manifest and contributions), its
`locales/*.ftl`, and moves its menu entries, palette entries, shortcuts, settings and bar items
to the dock points. Planned modules: `ai` (assistant and agent), `files` (file tree), `case`
(case file, evidence, timeline), `secrets`, `checks` (connection checks), `soc` (decoders, IOC, triage),
`relay` (share, admin), `broadcast`, `agents` (coding agents), `tunnels` (tunnel and VPN per pane),
`blocks` (command blocks), `filler` (password filler), `presentation`, `clipboard` (history),
`preview` (file preview, new). Switched off, a module does nothing and shows nothing.

State (P32, M0): `src/modules/mod.rs` (`Builtin`, `BUILTINS`), `app.rs` (`ModulesApp`: registry, catalogues,
`modules.toml`, `apply` into the keymap), `page.rs` (the Modules page), `switch.rs` (the switch in the app: hooks,
toasts, menu entries), `store.rs` (the file). `clipboard` and `preview` are the modules that have moved; the other
thirteen are `Builtin::new` lines that own their rows of the command table. `command_rights.rs` is the
`RightCheck` over `rights_app` (the user is never asked, the policy still wins).

## Customise mode

A mode of the main window (mockup 3): list of available items on the left (searchable, grouped
by owner), the bars (head bar, pane header, pane footer, status bar) in the middle as drop
targets, the modules page on the right. Drag from the list into a bar, within a bar to reorder,
out of a bar to remove. Stored as `BarLayout`; "Reset" restores the defaults of the modules.

## Plan: strands and agents

| Strand | Content | Needs |
|---|---|---|
| R | 2.4.1 / 2.5.0 / 2.6.0 release preparation | independent |
| F | crates: ids, tokens, fluent, commands+events, rights, settings, inventory, layout, docks+modules | this page |
| S | app shell: layout tree and docks in the GUI, tab/pane model, sessions | `patina-layout` |
| W | wiring: commands/keymap/palette/menus, settings window from the schema, rights/policy, i18n, tokens, inventory | F crates |
| P | plugin API 7: WIT, host, Lua, dock points in the GUI, SDK, examples, docs | F crates, S |
| M | the built-in modules | W, S |
| C | customise mode, modules page | docks, M |
| Q | security reviews | P (first), all (second) |
