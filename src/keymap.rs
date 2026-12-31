// SPDX-License-Identifier: GPL-3.0-or-later
//! The commands of the application and the keyboard shortcuts that run them.
//!
//! [`Keymap`] is the app's view of `patina_commands`: the [`Registry`] of all commands (built from
//! `commands_table.rs`, plus the commands of plugins), the shortcuts as [`Binding`]s of three
//! sources (default, plugin, user), and the lookup of a key press in the context of the focused
//! pane. Menus, the palette and the settings page read titles, chords and conflicts from here;
//! running a command is `App::run_command` (see `commands_app.rs`).
//!
//! [`Action`] is the typed handle of the shortcuts of Patina 2.x that core keeps; its id, English title,
//! default chord and key repeat come from the command table, so there is one place that says
//! what a command is. `docs/commands.md` maps the 2.x names to the ids.
//!
//! # The `[keys]` table of the config
//! `"<command id>" = "<chord>"` (an empty chord: no shortcut). Only the user's changes are
//! stored. The 2.x names (`new_tab`) are not read: they are unknown ids and are reported.
//! See `patina_commands` for the chord syntax, the reserved chords and which binding wins.

use std::collections::{BTreeMap, BTreeSet};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use patina_commands::{Binding, Command, Registry, Source};
use patina_docks::{apply_commands, ActiveContributions};
use patina_ids::{valid_id, CommandId, ModuleId, MsgRef, PluginId, Right};
use patina_when::{Context, When};

pub use patina_commands::{BindError, Chord, ChordKey, Lookup, NamedKey, ParseError, Reserved};

use crate::commands_table::{self, Row, ACTIONS, ROWS};
use crate::i18n::{fill, tr};

/// Every shortcut of Patina 2.x, in display order: the typed handle of the first [`ACTIONS`]
/// rows of the command table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    NewTab,
    /// Open a new window with one tab.
    NewWindow,
    NextTab,
    PrevTab,
    MoveTabLeft,
    MoveTabRight,
    SplitBelow,
    SplitBeside,
    ClosePane,
    FocusLeft,
    FocusRight,
    FocusUp,
    FocusDown,
    Copy,
    Paste,
    SelectAll,
    Search,
    /// Search the text of every pane of every window.
    SearchAllPanes,
    DeleteWordLeft,
    DeleteWordRight,
    WordLeft,
    WordRight,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    RenamePane,
    OpenSettings,
    OpenHostList,
    /// Switch the input editor of the focused pane on or off (see `editor/`).
    ToggleEditor,
    ConnectToHost,
    /// Scroll to the previous prompt (needs the shell integration).
    PrevPrompt,
    /// Scroll to the next prompt (needs the shell integration).
    NextPrompt,
    /// Scroll to the previous command that failed (needs the shell integration).
    PrevFailedPrompt,
    /// Scroll to the next command that failed (needs the shell integration).
    NextFailedPrompt,
    /// Open the command palette.
    CommandPalette,
    /// Show only the focused pane in its tab, or bring the others back.
    MaximizePane,
    /// Swap the focused pane with its neighbour in that direction (the keyboard
    /// way to drag a pane by its name).
    MovePaneLeft,
    MovePaneRight,
    MovePaneUp,
    MovePaneDown,
    /// Put the keyboard focus on the buttons of the notice, crash and update bars.
    FocusBars,
    /// Choose a snippet to insert (the command palette, showing only snippets).
    OpenSnippets,
    /// Rename the visible tab (inline, in the tab strip).
    RenameTab,
    /// Close the visible tab with all its panes (a protected tab asks first).
    CloseTab,
    /// Open the context menu of the focused pane at its text cursor. The Menu key does
    /// the same; it is fixed and no chord.
    ContextMenu,
    /// The overview of all keyboard shortcuts (the palette with only them). Ctrl+Shift+? and
    /// the Help key do the same; they are fixed and no chord.
    ShowShortcuts,
    /// Open the most recently closed tab or pane again (the palette lists the last ten).
    ReopenClosed,
    /// Mark the line at the cursor (or the selection's first line) in the scrollback, or unmark it.
    ToggleBookmark,
    /// Scroll to the previous bookmark of the focused pane.
    PrevBookmark,
    /// Scroll to the next bookmark of the focused pane.
    NextBookmark,
    /// Pause or resume the rules that run commands without asking (only while automatic is on).
    PauseAutomatic,
    /// Show or hide the runbooks in the sidebar (see `runbooks_app.rs`).
    ToggleRunbooks,
    /// The long commands running in all panes of all windows (see `jobs.rs`).
    JobOverview,
    /// Choose a workspace to switch to (the command palette, showing only workspaces).
    SwitchWorkspace,
    /// Show or hide the host cockpit in the sidebar (see `cockpit_app.rs`).
    ToggleHostCockpit,
    /// Show or hide a plugin's sidebar: the one shown last, the only one, or a choice in the
    /// command palette (see `plugin_panel_app.rs`).
    TogglePluginPanel,
}

impl Action {
    /// All actions in display order (the order of the first rows of the command table).
    pub const ALL: [Action; ACTIONS] = [
        Action::NewTab,
        Action::NewWindow,
        Action::NextTab,
        Action::PrevTab,
        Action::MoveTabLeft,
        Action::MoveTabRight,
        Action::SplitBelow,
        Action::SplitBeside,
        Action::ClosePane,
        Action::FocusLeft,
        Action::FocusRight,
        Action::FocusUp,
        Action::FocusDown,
        Action::Copy,
        Action::Paste,
        Action::SelectAll,
        Action::Search,
        Action::SearchAllPanes,
        Action::DeleteWordLeft,
        Action::DeleteWordRight,
        Action::WordLeft,
        Action::WordRight,
        Action::ZoomIn,
        Action::ZoomOut,
        Action::ZoomReset,
        Action::RenamePane,
        Action::OpenSettings,
        Action::OpenHostList,
        Action::ToggleEditor,
        Action::ConnectToHost,
        Action::PrevPrompt,
        Action::NextPrompt,
        Action::PrevFailedPrompt,
        Action::NextFailedPrompt,
        Action::CommandPalette,
        Action::MaximizePane,
        Action::MovePaneLeft,
        Action::MovePaneRight,
        Action::MovePaneUp,
        Action::MovePaneDown,
        Action::FocusBars,
        Action::OpenSnippets,
        Action::RenameTab,
        Action::CloseTab,
        Action::ContextMenu,
        Action::ShowShortcuts,
        Action::ReopenClosed,
        Action::ToggleBookmark,
        Action::PrevBookmark,
        Action::NextBookmark,
        Action::PauseAutomatic,
        Action::ToggleRunbooks,
        Action::JobOverview,
        Action::SwitchWorkspace,
        Action::ToggleHostCockpit,
        Action::TogglePluginPanel,
    ];

    fn row(self) -> &'static Row {
        &ROWS[self as usize]
    }

    /// The command id (`tab.new`).
    pub fn id(self) -> &'static str {
        self.row().id
    }

    pub fn command(self) -> CommandId {
        CommandId(self.id().to_owned())
    }

    /// The action of a command id, for the commands that have one.
    pub fn from_id(id: &str) -> Option<Action> {
        let index = ROWS[..ACTIONS].iter().position(|row| row.id == id)?;
        Some(Action::ALL[index])
    }

    /// English title (the translation key).
    pub fn english_label(self) -> &'static str {
        self.row().english
    }

    /// Title in the current UI language.
    pub fn label(self) -> &'static str {
        tr(self.english_label())
    }

    /// The built-in chord.
    pub fn default_chord(self) -> Chord {
        self.row()
            .chord
            .and_then(|text| Chord::parse(text).ok())
            .unwrap_or_else(|| Chord::new(true, true, true, ChordKey::Char('?')))
    }

    /// What a word editing action types into the shell, in the Emacs/readline
    /// convention most shells understand: ESC DEL (delete the word to the left),
    /// ESC d (the word to the right), ESC b and ESC f (one word back and forward).
    /// `None` for all other actions.
    pub fn shell_bytes(self) -> Option<&'static [u8]> {
        match self {
            Action::DeleteWordLeft => Some(b"\x1b\x7f"),
            Action::DeleteWordRight => Some(b"\x1bd"),
            Action::WordLeft => Some(b"\x1bb"),
            Action::WordRight => Some(b"\x1bf"),
            _ => None,
        }
    }
}

/// The localised display form of a chord (`Ctrl+Shift+T`).
pub fn chord_label(chord: &Chord) -> String {
    crate::i18n::tr_chord(&chord.to_string())
}

fn named_from_iced(named: Named) -> Option<NamedKey> {
    Some(match named {
        Named::ArrowLeft => NamedKey::Left,
        Named::ArrowRight => NamedKey::Right,
        Named::ArrowUp => NamedKey::Up,
        Named::ArrowDown => NamedKey::Down,
        Named::PageUp => NamedKey::PageUp,
        Named::PageDown => NamedKey::PageDown,
        Named::Home => NamedKey::Home,
        Named::End => NamedKey::End,
        Named::Insert => NamedKey::Insert,
        Named::Delete => NamedKey::Delete,
        Named::Backspace => NamedKey::Backspace,
        Named::Space => NamedKey::Space,
        Named::Tab => NamedKey::Tab,
        Named::Enter => NamedKey::Enter,
        Named::Escape => NamedKey::Escape,
        Named::F1 => NamedKey::F(1),
        Named::F2 => NamedKey::F(2),
        Named::F3 => NamedKey::F(3),
        Named::F4 => NamedKey::F(4),
        Named::F5 => NamedKey::F(5),
        Named::F6 => NamedKey::F(6),
        Named::F7 => NamedKey::F(7),
        Named::F8 => NamedKey::F(8),
        Named::F9 => NamedKey::F(9),
        Named::F10 => NamedKey::F(10),
        Named::F11 => NamedKey::F(11),
        Named::F12 => NamedKey::F(12),
        _ => return None,
    })
}

/// The chord of a key event, or `None` for pure modifier keys and keys that cannot be part of a
/// chord. Does not check reservations.
pub fn chord_from_event(key: &Key, modifiers: Modifiers) -> Option<Chord> {
    let (ctrl, shift, alt) = (modifiers.control(), modifiers.shift(), modifiers.alt());
    match key {
        Key::Character(text) => {
            let mut chars = text.as_str().chars();
            match (chars.next(), chars.next()) {
                (Some(' '), None) => Some(Chord::new(
                    ctrl,
                    shift,
                    alt,
                    ChordKey::Named(NamedKey::Space),
                )),
                (Some(c), None) => Chord::of_char(ctrl, shift, alt, c),
                _ => None,
            }
        }
        Key::Named(named) => Some(Chord::new(
            ctrl,
            shift,
            alt,
            ChordKey::Named(named_from_iced(*named)?),
        )),
        Key::Unidentified => None,
    }
}

/// The chord of a key event if it can be a shortcut. Shift is dropped for symbols, so
/// Ctrl+Shift+- would match Ctrl+Minus; if the shifted key gives a control code (Ctrl+_ = 0x1f,
/// the readline undo; Ctrl+{ = ESC; Ctrl+~ = 0x1e), the terminal gets it instead.
pub fn event_chord(key: &Key, modifiers: Modifiers, text: Option<&str>) -> Option<Chord> {
    let chord = chord_from_event(key, modifiers)?;
    let shifted_symbol = modifiers.control()
        && modifiers.shift()
        && matches!(chord.key, ChordKey::Char(_))
        && !chord.shift;
    if shifted_symbol && crate::keys::control_char(text).is_some() {
        return None;
    }
    Some(chord)
}

/// Why a chord was not taken, in the UI language.
pub fn bind_error_message(error: &BindError) -> String {
    match error {
        BindError::Reserved(Reserved::FixedKey) => {
            tr("This key is reserved and cannot be used.").to_owned()
        }
        BindError::Reserved(Reserved::NeedsModifier) => {
            tr("Shortcuts need Ctrl or Alt.").to_owned()
        }
        BindError::Reserved(Reserved::ControlCode) => {
            tr("This combination is a terminal control code and cannot be used.").to_owned()
        }
        BindError::Reserved(Reserved::Unwritable) => {
            tr("This key cannot be written as a shortcut.").to_owned()
        }
        BindError::TooMany => tr("There are too many shortcuts.").to_owned(),
    }
}

/// A chord text that could not be read, in the UI language.
fn parse_error_text(error: &ParseError) -> String {
    match error {
        ParseError::Empty => tr("empty shortcut").to_owned(),
        ParseError::TooLong => tr("shortcut is too long").to_owned(),
        ParseError::ModifierOnly => tr("shortcut has no key").to_owned(),
        ParseError::UnknownKey(key) => fill(tr("unknown key \"{key}\""), &[("key", key)]),
        ParseError::DuplicateModifier(modifier) => fill(
            tr("modifier \"{modifier}\" given twice"),
            &[("modifier", modifier)],
        ),
    }
}

/// The prefix of the commands of plugins: `plugin.<plugin>.<command>`.
pub const PLUGIN_PREFIX: &str = "plugin.";

/// The command id of command `command` of plugin `plugin`.
pub fn plugin_id(plugin: &str, command: &str) -> String {
    format!("{PLUGIN_PREFIX}{plugin}.{command}")
}

/// A command of a plugin as the app hands it over (API 4 and later).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginCommand {
    pub plugin: String,
    pub command: String,
    /// What the lists show ("<plugin>: <command>").
    pub title: String,
    /// The shortcut the manifest asks for; only given when the plugin may have shortcuts.
    pub default: Option<Chord>,
    /// Where the command is offered (`applies`) and the arguments it takes.
    pub when: When,
    pub specs: Vec<patina_commands::ArgSpec>,
    /// Where the shortcut works (`applies` of the shortcut) and the arguments it passes.
    pub key_when: When,
    pub key_args: patina_commands::Args,
}

impl PluginCommand {
    pub fn id(&self) -> String {
        plugin_id(&self.plugin, &self.command)
    }
}

/// The module that owns the commands of a plugin.
fn plugin_owner(plugin: &str) -> String {
    format!("{PLUGIN_PREFIX}{plugin}")
}

/// Whether the line of the shortcut `id` is kept although no command of this run has it: a plugin
/// that is not loaded now, a module that is switched off. Saving must not lose it.
fn is_kept_id(id: &str) -> bool {
    valid_id(id)
        && (id.starts_with(PLUGIN_PREFIX)
            || id.split('.').next().is_some_and(|word| {
                crate::commands_facts::MODULES.contains(&word) && id.contains('.')
            }))
}

/// Whether a line of `[keys]` is one of this version: a command of the table, of a plugin or of a
/// module. Other lines (ids of another version) are not read and not touched when the shortcuts
/// are saved.
pub fn is_own_id(id: &str) -> bool {
    commands_table::row_of(id).is_some() || is_kept_id(id)
}

/// The command a table row stands for.
fn command_of(row: &Row) -> Option<Command> {
    Some(Command {
        id: CommandId::parse(row.id).ok()?,
        owner: ModuleId::parse(row.owner).ok()?,
        title: MsgRef::new(&row.title_key()),
        category: row.category(),
        // The commands of the table that take an argument: the path `preview.open` shows and the
        // host `hosts.connect` opens.
        args: match row.id {
            "preview.open" => vec![patina_commands::ArgSpec::new(
                "path",
                MsgRef::new("cmd-preview-open-path"),
                patina_commands::ArgKind::Text { max_len: 4096 },
            )
            .optional()],
            // A host of the inventory or an address typed as in the quick connect (API 7.1).
            "hosts.connect" => vec![patina_commands::ArgSpec::new(
                "host",
                MsgRef::new("cmd-hosts-connect-host"),
                patina_commands::ArgKind::Text { max_len: 300 },
            )
            .optional()],
            _ => Vec::new(),
        },
        when: When::parse(row.when).ok()?,
        right: Some(Right(row.right.to_owned())),
        repeats: row.repeats,
    })
}

/// The commands and default shortcuts of the table rows an owner has: `core`, or a module that has
/// not moved into `src/modules/<name>/module.rs` yet (a module there brings its own).
pub fn table_parts(owner: &str) -> (Vec<Command>, Vec<Binding>) {
    let mut commands = Vec::new();
    let mut bindings = Vec::new();
    for row in ROWS.iter().filter(|row| row.owner == owner) {
        let Some(command) = command_of(row) else {
            log::error!("command table: bad row {}", row.id);
            continue;
        };
        if let Some(chord) = row.chord.and_then(|text| Chord::parse(text).ok()) {
            bindings.push(Binding::new(chord, command.id.clone(), Source::Default));
        }
        commands.push(command);
    }
    (commands, bindings)
}

/// The commands and their shortcuts.
#[derive(Clone, Debug)]
pub struct Keymap {
    registry: Registry,
    map: patina_commands::Keymap,
    /// The commands in display order (the table, then the plugins').
    order: Vec<CommandId>,
    /// The plugin commands now registered, for their titles and for syncing again.
    plugin_commands: Vec<PluginCommand>,
    /// The titles of the commands of modules that are not in the command table: English and
    /// German, from the module's own catalogue (`apply_active`).
    titles: BTreeMap<CommandId, [String; 2]>,
}

impl PartialEq for Keymap {
    fn eq(&self, other: &Keymap) -> bool {
        self.map == other.map && self.plugin_commands == other.plugin_commands
    }
}

impl Default for Keymap {
    fn default() -> Self {
        let mut registry = Registry::new();
        let mut map = patina_commands::Keymap::new();
        let mut order = Vec::with_capacity(ROWS.len());
        for row in ROWS {
            let Some(command) = command_of(row) else {
                log::error!("command table: bad row {}", row.id);
                continue;
            };
            let id = command.id.clone();
            if let Err(error) = registry.register(command) {
                log::error!("command table: {error}");
                continue;
            }
            if let Some(chord) = row.chord.and_then(|text| Chord::parse(text).ok()) {
                if let Err(error) = map.add(Binding::new(chord, id.clone(), Source::Default)) {
                    log::error!("command table: {}: {error}", row.id);
                }
            }
            order.push(id);
        }
        Keymap {
            registry,
            map,
            order,
            plugin_commands: Vec::new(),
            titles: BTreeMap::new(),
        }
    }
}

impl Keymap {
    /// The keymap of the table plus what the built-in modules bring (tests: the app's own).
    #[cfg(test)]
    pub fn with_builtin_modules() -> Keymap {
        let mut keymap = Keymap::default();
        let problems = crate::modules::ModulesApp::open(None).apply(&mut keymap);
        assert!(problems.is_empty(), "{problems:?}");
        keymap
    }

    /// Builds a keymap from the config overrides (`[keys]`, command id -> chord). Problems never
    /// fail: the command keeps its default and a notice is returned for every line that is
    /// unknown, unreadable, reserved or a chord that two lines of the user give.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the fuzz crate builds keymaps from the table")
    )]
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> (Keymap, Vec<String>) {
        Keymap::from_overrides_on(Keymap::default(), overrides)
    }

    /// [`Keymap::from_overrides`] on a keymap that already has the commands of the modules that
    /// are on (`apply_active`).
    pub fn from_overrides_on(
        mut keymap: Keymap,
        overrides: &BTreeMap<String, String>,
    ) -> (Keymap, Vec<String>) {
        let mut notices = Vec::new();
        // The table order decides which of two lines with the same chord keeps it.
        let position = |id: &str| keymap.order.iter().position(|c| c.as_str() == id);
        let mut lines: Vec<(&String, &String)> = overrides.iter().collect();
        lines.sort_by_key(|(id, _)| (position(id).unwrap_or(usize::MAX), (*id).clone()));
        let mut taken: BTreeSet<Chord> = BTreeSet::new();
        for (id, text) in lines {
            let known = keymap.registry.get(&CommandId(id.clone())).is_some();
            if !known && !is_kept_id(id) {
                notices.push(fill(
                    tr("Unknown shortcut action \"{id}\" ignored."),
                    &[("id", &id.chars().take(64).collect::<String>())],
                ));
                continue;
            }
            let command = CommandId(id.clone());
            if text.trim().is_empty() {
                let _ = keymap.map.rebind(&command, None);
                continue;
            }
            let chord = match Chord::parse(text) {
                Ok(chord) => chord,
                Err(error) => {
                    notices.push(fill(
                        tr("Invalid shortcut for \"{id}\" ({error}); using the default."),
                        &[("id", id), ("error", &parse_error_text(&error))],
                    ));
                    continue;
                }
            };
            if chord.check_assignable().is_err() {
                // The user's text last: a "{id}" in it stays as it is.
                notices.push(fill(
                    tr("Shortcut \"{shortcut}\" for \"{id}\" is reserved; using the default."),
                    &[("id", id), ("shortcut", text)],
                ));
                continue;
            }
            if taken.contains(&chord) {
                notices.push(fill(
                    tr("Shortcut \"{shortcut}\" is used twice; \"{id}\" uses its default again."),
                    &[("id", id), ("shortcut", &chord_label(&chord))],
                ));
                continue;
            }
            if keymap.map.rebind(&command, Some(chord)).is_err() {
                notices.push(fill(
                    tr("Invalid shortcut for \"{id}\"; using the default."),
                    &[("id", id)],
                ));
                continue;
            }
            taken.insert(chord);
            // A default of another command that the user's line takes over: legal, but said.
            for other in keymap.clashes(id, &chord) {
                notices.push(fill(
                    tr("Shortcut \"{shortcut}\" of \"{id}\" is also used by \"{other}\"; \"{id}\" wins."),
                    &[
                        ("id", id),
                        ("other", other.as_str()),
                        ("shortcut", &chord_label(&chord)),
                    ],
                ));
            }
        }
        (keymap, notices)
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The commands in display order.
    pub fn ids(&self) -> &[CommandId] {
        &self.order
    }

    /// Makes the registry and the shortcuts show exactly what the modules that are on add (see
    /// `patina_docks::apply_commands`; `active` holds the core's commands as well). `titles`
    /// gives the English and German title of a command that is not in the command table. The
    /// shortcuts of the user stay; the commands of plugins registered by `sync_plugin_commands`
    /// are put back. Returns what could not be taken over.
    pub fn apply_active(
        &mut self,
        active: &ActiveContributions,
        titles: &dyn Fn(&Command) -> [String; 2],
    ) -> Vec<String> {
        let plugins = std::mem::take(&mut self.plugin_commands);
        let problems = apply_commands(active, &mut self.registry, &mut self.map)
            .err()
            .unwrap_or_default();
        self.titles = active
            .commands
            .iter()
            .filter(|c| commands_table::row_of(c.value.id.as_str()).is_none())
            .map(|c| (c.value.id.clone(), titles(&c.value)))
            .collect();
        // The table's order first, then what the modules brought, then the plugins' commands.
        let present: BTreeSet<&CommandId> = active.commands.iter().map(|c| &c.value.id).collect();
        let mut order: Vec<CommandId> = ROWS
            .iter()
            .filter_map(|row| CommandId::parse(row.id).ok())
            .filter(|id| present.contains(id))
            .collect();
        let known: BTreeSet<CommandId> = order.iter().cloned().collect();
        order.extend(
            active
                .commands
                .iter()
                .map(|c| &c.value.id)
                .filter(|id| !known.contains(*id))
                .cloned(),
        );
        self.order = order;
        self.sync_plugin_commands(plugins);
        problems.iter().map(ToString::to_string).collect()
    }

    /// The commands a menu or the palette offers in this context.
    #[cfg(test)]
    pub fn visible(&self, ctx: &Context) -> Vec<&Command> {
        self.registry.visible(ctx)
    }

    /// The title of a command in the UI language (a plugin command's own title).
    pub fn title_of(&self, id: &str) -> String {
        if let Some(command) = self.plugin_commands.iter().find(|c| c.id() == id) {
            return command.title.clone();
        }
        if let Some(row) = commands_table::row_of(id) {
            return tr(row.english).to_owned();
        }
        self.module_title(id, crate::i18n::language())
            .unwrap_or_else(|| id.to_owned())
    }

    /// The title of a command a module brought (not in the command table), in a language.
    pub fn module_title(&self, id: &str, lang: crate::i18n::Lang) -> Option<String> {
        let titles = self.titles.get(&CommandId(id.to_owned()))?;
        Some(titles[usize::from(lang == crate::i18n::Lang::De)].clone())
    }

    /// The chord that runs the command; `None` if it has none.
    pub fn chord_of(&self, id: &str) -> Option<Chord> {
        self.map.chord_of(&CommandId(id.to_owned()))
    }

    pub fn chord(&self, action: Action) -> Option<Chord> {
        self.chord_of(action.id())
    }

    /// Localised display text of a command's chord (menus, the palette); empty without one.
    pub fn label_of(&self, id: &str) -> String {
        self.chord_of(id)
            .map(|chord| chord_label(&chord))
            .unwrap_or_default()
    }

    pub fn shortcut_label(&self, action: Action) -> String {
        self.label_of(action.id())
    }

    /// Whether the command has none of the user's changes.
    pub fn is_default_id(&self, id: &str) -> bool {
        self.map.is_default(&CommandId(id.to_owned()))
    }

    #[cfg(test)]
    pub fn is_default(&self, action: Action) -> bool {
        self.is_default_id(action.id())
    }

    /// Whether any binding has this chord (asked before the context is built).
    pub fn is_bound(&self, chord: &Chord) -> bool {
        self.map.all().iter().any(|binding| binding.chord == *chord)
    }

    /// The command a key press runs in `ctx`: bindings whose `when` is true, of commands that
    /// are known, switched on and apply here; the user's beat a plugin's, a plugin's the default.
    pub fn lookup_event(
        &self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        ctx: &Context,
    ) -> Lookup {
        match event_chord(key, modifiers, text) {
            Some(chord) => self.map.lookup_in(&self.registry, &chord, ctx),
            None => Lookup::None,
        }
    }

    /// The action a key press is bound to whatever the context (the input editor asks it, to
    /// leave the app's shortcuts to the app; whether one applies is `App::key_command`'s call).
    pub fn action_for_chord(
        &self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> Option<Action> {
        let chord = event_chord(key, modifiers, text)?;
        match self.map.lookup(&chord, &Context::default()) {
            Lookup::Run(id, _) => Action::from_id(id.as_str()),
            Lookup::None | Lookup::Ambiguous(_) => None,
        }
    }

    /// The other commands that already use `chord` where a binding of `id` could apply: what
    /// the settings page warns about.
    pub fn clashes(&self, id: &str, chord: &Chord) -> Vec<CommandId> {
        let mut others = self
            .map
            .would_conflict(&CommandId(id.to_owned()), chord, &When::always());
        others.retain(|other| self.offered(other));
        others
    }

    /// Whether the command is offered now: known, and its module is on. The shortcut of a command
    /// that is not (its module is off, its plugin is not loaded) takes no key from anyone, so it
    /// is no conflict either; the user's line for it stays and counts again when it is back.
    fn offered(&self, id: &CommandId) -> bool {
        self.registry
            .get(id)
            .is_some_and(|command| self.registry.is_owner_enabled(&command.owner))
    }

    /// The conflicts of the commands that are offered now.
    fn live_conflicts(&self) -> Vec<patina_commands::Conflict> {
        let mut conflicts = self.map.conflicts();
        conflicts.retain(|c| self.offered(&c.first.command) && self.offered(&c.second.command));
        conflicts
    }

    /// The commands that share a chord with `id` right now (the red marker of the settings).
    pub fn conflicts_of(&self, id: &str) -> Vec<CommandId> {
        let mut out = BTreeSet::new();
        for conflict in self.live_conflicts() {
            for (mine, other) in [
                (&conflict.first, &conflict.second),
                (&conflict.second, &conflict.first),
            ] {
                if mine.command.as_str() == id {
                    out.insert(other.command.clone());
                }
            }
        }
        out.into_iter().collect()
    }

    /// Whether any two live bindings clash.
    #[cfg(test)]
    pub fn has_conflicts(&self) -> bool {
        !self.live_conflicts().is_empty()
    }

    /// Gives a command a chord of the user's. Reserved chords are refused; a chord another
    /// command uses is taken (the user's binding wins) and the others are returned for a warning.
    pub fn set_id(&mut self, id: &str, chord: Chord) -> Result<Vec<CommandId>, BindError> {
        let others = self.clashes(id, &chord);
        self.map.rebind(&CommandId(id.to_owned()), Some(chord))?;
        Ok(others)
    }

    #[cfg(test)]
    pub fn set(&mut self, action: Action, chord: Chord) -> Result<Vec<CommandId>, BindError> {
        self.set_id(action.id(), chord)
    }

    /// Removes the command's shortcut (kept as an empty value in the config).
    pub fn remove_id(&mut self, id: &str) {
        let _ = self.map.rebind(&CommandId(id.to_owned()), None);
    }

    #[cfg(test)]
    pub fn remove(&mut self, action: Action) {
        self.remove_id(action.id());
    }

    /// Back to the default shortcut of one command.
    pub fn reset_id(&mut self, id: &str) {
        self.map.reset(&CommandId(id.to_owned()));
    }

    #[cfg(test)]
    pub fn reset(&mut self, action: Action) {
        self.reset_id(action.id());
    }

    pub fn reset_all(&mut self) {
        self.map.reset_all();
    }

    /// The user's changes as stored in `[keys]`.
    pub fn overrides(&self) -> BTreeMap<String, String> {
        self.map.user_overrides()
    }

    pub fn has_overrides(&self) -> bool {
        !self.map.user_overrides().is_empty()
    }

    /// Replaces the commands of plugins (after plugins loaded or their rights changed): the
    /// registry and the plugin bindings follow. The user's own shortcuts of plugin commands
    /// stay, also for a plugin that is gone.
    pub fn sync_plugin_commands(&mut self, commands: Vec<PluginCommand>) {
        if self.plugin_commands == commands {
            return;
        }
        let touched: BTreeSet<String> = self
            .plugin_commands
            .iter()
            .chain(commands.iter())
            .map(|c| c.plugin.clone())
            .collect();
        for plugin in &touched {
            if let Ok(owner) = ModuleId::parse(&plugin_owner(plugin)) {
                self.registry.remove_owner(&owner);
            }
            self.map.remove_plugin(&PluginId(plugin.clone()));
        }
        self.order
            .retain(|id| !id.as_str().starts_with(PLUGIN_PREFIX));
        let mut kept = Vec::with_capacity(commands.len());
        for command in commands {
            let Some(id) = self.register_plugin_command(&command) else {
                continue;
            };
            if let Some(chord) = command.default {
                // A plugin never takes a chord that is in use: Patina's own shortcuts, the
                // user's and those of plugins loaded before win. The line of the user for a
                // command that is not offered (its plugin is not loaded) takes no key from
                // anyone: it stays in the file and counts again when the plugin is back, and
                // the user's line then wins over the default of the other plugin.
                let taken = self
                    .map
                    .all()
                    .iter()
                    .any(|binding| binding.chord == chord && self.offered(&binding.command));
                let source = Source::Plugin(PluginId(command.plugin.clone()));
                let binding = Binding::new(chord, id.clone(), source)
                    .with_when(command.key_when.clone())
                    .with_args(command.key_args.clone());
                if taken || self.map.add(binding).is_err() {
                    log::warn!("the shortcut of the plugin command {id} was refused");
                }
            }
            self.order.push(id);
            kept.push(command);
        }
        self.plugin_commands = kept;
    }

    fn register_plugin_command(&mut self, command: &PluginCommand) -> Option<CommandId> {
        let id = CommandId::parse(&command.id()).ok()?;
        let owner = ModuleId::parse(&plugin_owner(&command.plugin)).ok()?;
        let registered = self.registry.register(Command {
            id: id.clone(),
            owner,
            title: MsgRef::new(&format!("cmd-{}", id.as_str().replace('.', "-"))),
            category: "plugin",
            args: command.specs.clone(),
            when: command.when.clone(),
            right: Some(Right("commands.invoke".to_owned())),
            repeats: false,
        });
        registered.is_ok().then_some(id)
    }
}

#[cfg(test)]
mod tests;
