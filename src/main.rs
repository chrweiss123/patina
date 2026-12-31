// SPDX-License-Identifier: GPL-3.0-or-later
//! Patina - a lean terminal with split panes.

mod accent;
mod allsearch;
mod anim;
mod bars_store;
mod base64;
mod blocks;
mod bookmarks;
mod boxdraw;
mod capture;
mod changelog;
mod cleantext;
mod clock;
mod cockpit;
mod cockpit_app;
mod colors;
mod comfort_app;
mod command_rights;
mod commands_app;
mod commands_facts;
mod commands_table;
mod compare;
mod compare_app;
mod compare_card;
mod config;
mod config_check;
#[cfg(test)]
mod conformance;
mod connection;
mod conntype;
mod copyfmt;
mod cpu_time;
mod crashlog;
mod customize;
mod divider;
mod dnd;
mod dnd_app;
mod done_notice;
mod dropdown;
mod editor;
mod editor_app;
mod envpath;
mod export_file;
mod extras;
mod extras_app;
mod failures;
mod first_start;
mod focus;
mod fonts;
mod formats;
mod frame_pace;
mod git_app;
mod git_info;
mod graphics;
mod group;
mod group_app;
mod guard;
mod host_info;
mod host_info_app;
mod hostcopy;
mod hostcopy_app;
mod hostdialog;
mod hostedit;
mod hostlinks;
mod hosts;
mod hyperlinks;
mod i18n;
mod icons;
mod instance;
mod inventory_app;
mod inventory_import;
mod inventory_lists;
mod inventory_store;
mod jobs;
mod kbd_guard;
mod keyhelp;
mod keymap;
mod keyring;
mod keys;
mod kitty_app;
mod kitty_keys;
mod layouts;
mod library;
mod library_app;
mod linkcard;
mod linkmenu;
mod links;
mod listwindow;
mod logging;
mod loghl;
mod loghl_app;
#[cfg(test)]
mod look_shots;
mod menu;
mod menu_app;
mod meter;
mod meter_app;
mod modal;
mod modules;
mod mouse_report;
mod netwatch;
mod notes_app;
mod notify;
mod osc133;
mod osc7;
mod outdiff;
mod outdiff_app;
mod outdiff_card;
mod overlay;
mod pages;
mod pages_app;
#[cfg(test)]
mod pages_app_tests;
mod palette;
mod palette_entries;
mod palette_match;
mod pane_kinds;
mod panedrag;
mod panegap;
mod panelayout;
mod panename;
mod persist_app;
mod persist_client;
mod persist_daemon;
mod persist_proto;
mod persist_ring;
mod persist_sock;
mod picker;
mod plugin;
mod plugin_app;
mod plugin_marks;
mod plugin_net;
mod plugin_ui;
mod policy;
mod portal;
mod present;
mod present_app;
#[cfg(test)]
mod present_cover;
mod present_view;
mod profile_menu;
mod profiles;
mod progress;
mod quit_signal;
mod ratelimit;
mod recorder;
mod recovery;
mod recovery_app;
mod render_mode;
mod reopen;
mod rights_app;
mod rights_card;
mod rights_gate;
mod rights_store;
mod rights_titles;
mod rule_form;
mod rulelog;
mod rules;
mod rules_app;
mod rules_editor_app;
mod runbook;
mod runbook_card;
mod runbooks_app;
mod schemes;
mod scrollback_io;
mod search;
mod search_index;
mod selection_text;
mod semsearch;
mod semsearch_app;
mod serial;
mod serial_app;
mod serial_port;
mod session;
mod session_state;
mod settings_agent;
mod settings_app;
mod settings_conn;
mod settings_editor;
mod settings_extras;
mod settings_hosts;
mod settings_inventory;
mod settings_keys;
mod settings_layouts;
mod settings_library;
mod settings_meter;
mod settings_pages;
mod settings_plugins;
mod settings_policy;
mod settings_profiles;
mod settings_rights;
mod settings_rules;
mod settings_save;
mod settings_search;
mod settings_selections;
mod settings_snippets;
mod settings_tools;
mod settings_transfer;
mod settings_ui;
mod settings_workspaces;
mod sftp;
mod shell;
mod shell_modes;
mod shellint;
#[cfg(test)]
mod shots;
#[cfg(test)]
mod shots_matrix;
mod sidebar;
mod snippet_card;
mod snippet_scope;
mod snippets;
mod sshmux;
mod sshmux_app;
mod startup;
#[cfg(test)]
mod stress;
mod subprocess;
mod tabdrag;
mod table;
mod table_app;
mod table_card;
mod tabmenu;
mod tap;
#[cfg(test)]
mod terminal_core_tests;
mod terminal_settings;
#[cfg(test)]
mod test_dir;
#[cfg(test)]
mod test_env;
#[cfg(test)]
mod test_https;
mod theme;
mod themefile;
mod ticker;
mod timestamp;
mod tip;
mod titlebar;
mod tmux_app;
mod tmux_cm;
mod tmux_layout;
mod tmux_link;
mod toast;
mod tokens_iced;
#[cfg(test)]
mod tokens_shots;
mod toolcheck;
mod transfer;
mod transfer_app;
mod tzif;
mod ui;
mod update_check;
mod updater;
mod urlhost;
mod userhost;
mod ustar;
mod view;
mod watch;
mod watch_app;
mod watch_card;
mod whatsnew;
mod whatsnew_data;
mod windows;
mod workspaces;
mod workspaces_app;

use crate::present_view::text;
// Where the code of the `relay` and `tunnels` modules lives (`src/modules/<name>/`); the old
// paths (`crate::remote::...`, `crate::vpn::...`) stay valid for everything that uses them.
use modules::relay as remote;
use modules::tunnels::{
    app as tunnel_app, list as tunnel_list, page as settings_tunnels, ssh as tunnels, vpn, vpn_app,
    vpn_page as settings_vpn,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::session::Shell;
use alacritty_terminal::event::{Event, WindowSize};
use alacritty_terminal::vte::ansi::Rgb;
use iced::futures::channel::mpsc::{self, UnboundedSender};
use iced::futures::StreamExt;
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::canvas::{Cache, Canvas};
use iced::widget::{column, container, stack, Space};
use iced::{Element, Length, Padding, Size, Subscription, Task, Theme};
use pages::{Axis, Dir as Direction};
use theme::PaneKind;

use crate::modules::broadcast::ring::Origin;
use config::DEFAULT_FONT_SIZE;
use divider::{min_pane_size, pane_padding_x, pane_padding_y};
use i18n::tr;
use keymap::{Action, Keymap};
use modal::Modal;
use panename::{RenameMsg, RenameState};
use search::{SearchMsg, SearchState};
use session::{sanitize_title, GridSize, PaneId, Session};
use titlebar::{Bar, TabId, TabLabel};
use view::{measure_cell, CellMetrics, Selecting, TerminalView, ViewEvent};
use windows::{all_tabs_mut, all_windows_mut, in_window, WinKey};

const APP_TITLE: &str = "Patina";
/// Window icon (256 px), embedded in the binary.
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../assets/logo/png/patina-icon-256.png");
const INITIAL_SIZE: Size = Size::new(960.0, 600.0);
/// Smallest window: the header bar with its buttons needs this width.
const MIN_SIZE: Size = Size::new(640.0, 360.0);

/// Whether the settings are the same as far as `config.toml` is concerned (the snippets, the
/// rules and the saved layouts are not in it; only the name of the start layout is).
fn same_config(a: &config::Settings, b: &config::Settings) -> bool {
    let mut a = a.clone();
    a.snippets = b.snippets.clone();
    a.rules = b.rules.clone();
    a.tunnels = b.tunnels.clone();
    a.workspaces = b.workspaces.clone();
    a.layouts.list = b.layouts.list.clone();
    a == *b
}

/// A window size in design pixels at the current interface scale. The window
/// system's scale factor is not involved: sizes are logical pixels.
fn scaled_size(size: Size) -> Size {
    Size::new(
        theme::dim::scaled(size.width),
        theme::dim::scaled(size.height),
    )
}

/// Smallest grid size that is reported to the shell.
const MIN_COLUMNS: usize = 2;
/// Longest tab label in the question before a protected tab closes, in characters.
const QUESTION_LABEL_CHARS: usize = 48;
const MIN_LINES: usize = 1;
/// Longest interval between two clicks on the title bar that counts as a double click.
const DOUBLE_CLICK_INTERVAL: Duration = Duration::from_millis(400);
/// Notices kept and shown at the same time.
const MAX_NOTICES: usize = 8;
const MAX_NOTICES_SHOWN: usize = 5;

/// Decodes the embedded icon. Under Wayland the desktop shows the icon via the
/// `.desktop` entry (app ID); the window icon takes effect where it is supported (X11).
fn window_icon() -> Option<iced::window::Icon> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(WINDOW_ICON_PNG))
        .read_info()
        .ok()?;
    let (color, depth) = reader.output_color_type();
    if color != png::ColorType::Rgba || depth != png::BitDepth::Eight {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    iced::window::icon::from_rgba(pixels, info.width, info.height).ok()
}

/// The session file this process may restore and save: `file` if it is the first Patina that
/// runs (with the lock that says so), `None` if another one owns it. That one keeps its layout;
/// this window starts with one fresh tab and never writes the file.
fn claim_session(file: Option<PathBuf>) -> (Option<PathBuf>, Option<session_state::InstanceLock>) {
    let Some(file) = file else {
        return (None, None);
    };
    match session_state::claim(&file) {
        session_state::Claim::Owner(lock) => (Some(file), lock),
        session_state::Claim::Busy => {
            log::info!("another Patina window owns the session; this one starts fresh and does not save it");
            (None, None)
        }
    }
}

/// `PATINA_DEBUG_KEYS=1` prints every keyboard event (and the shortcut it maps
/// to) to stderr, to diagnose keys that a desktop or input method changes.
/// Off by default: typed text would otherwise end up in logs.
fn debug_keys() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PATINA_DEBUG_KEYS").is_some_and(|value| value == "1"))
}

/// Prints one keyboard event for `PATINA_DEBUG_KEYS`; always returns false so
/// the event is handled as usual.
fn debug_key_event(event: &keyboard::Event, status: iced::event::Status) -> bool {
    eprintln!("patina: {status:?} {event:?}");
    false
}

/// Debug builds only (the module does not exist in release builds): an end-to-end check of the crash
/// report, not documented for users. `PATINA_DEBUG_PANIC=1` panics in a spawned thread about a second
/// after the start (with a message that is put together at run time, so the report must leave it out);
/// `PATINA_DEBUG_PANIC=main` panics on the UI thread at the first update (a fixed message).
#[cfg(debug_assertions)]
mod debug_panic {
    use std::sync::atomic::{AtomicBool, Ordering};

    static MAIN_PENDING: AtomicBool = AtomicBool::new(false);

    pub fn arm() {
        match std::env::var("PATINA_DEBUG_PANIC").as_deref() {
            Ok("1") => {
                let _ = std::thread::Builder::new()
                    .name("debug-panic".to_owned())
                    .spawn(|| {
                        std::thread::sleep(std::time::Duration::from_secs(1));
                        let number = 42;
                        panic!("debug panic in a thread, formatted with {number}");
                    });
            }
            Ok("main") => MAIN_PENDING.store(true, Ordering::SeqCst),
            _ => {}
        }
    }

    pub fn on_update() {
        if MAIN_PENDING.swap(false, Ordering::SeqCst) {
            panic!("debug panic on the UI thread");
        }
    }
}

fn main() -> iced::Result {
    // The session service (persistent sessions): nothing else of the program runs.
    if let Some(code) = persist_daemon::run_from_args(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    // The start helper of a VPN pane: sets up its namespaces, then becomes the shell.
    if let Some(code) = vpn::ns::run_from_args(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    // The root step of a self-update (run by pkexec): nothing else of the program runs.
    if let Some(code) = updater::root_install_from_args(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    // `patina secret get` and `patina run`: they ask the running Patina, never open a window.
    if let Some(code) = modules::secrets::access::cli::run_from_args(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    let (toggle, new_instance, no_plugins) = match instance::parse_args(std::env::args_os().skip(1))
    {
        // For package smoke tests and bug reports; does not open a window.
        instance::Cli::Version => {
            println!("patina {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        instance::Cli::Help => {
            print!("{}", instance::USAGE);
            return Ok(());
        }
        // For administrators; reads the policy (or the draft), changes nothing.
        instance::Cli::CheckPolicy(file) => {
            config_check::apply_cli_language();
            std::process::exit(policy::check_cli(file.as_deref()))
        }
        // For upgrades and bug reports; reads the user's files, writes nothing.
        instance::Cli::CheckConfig => std::process::exit(config_check::run()),
        // For packagers and scripts: the rename of the folders of 2.x, without a window.
        instance::Cli::FirstStart => {
            config_check::apply_cli_language();
            std::process::exit(first_start::run_cli())
        }
        // For plugin authors and the release job; never touches the installed plugins.
        instance::Cli::PluginTool(args) => std::process::exit(plugin::tool::run(&args)),
        instance::Cli::Run {
            toggle,
            new_instance,
            no_plugins,
            unknown,
        } => {
            for arg in unknown {
                eprintln!("patina: unknown argument {arg:?} ignored (see patina --help)");
            }
            let no_plugins = no_plugins
                || plugin_app::env_safe_mode(std::env::var("PATINA_NO_PLUGINS").ok().as_deref());
            // The safe mode runs on its own: a running Patina would keep its plugins.
            (toggle, new_instance || no_plugins, no_plugins)
        }
    };
    // The folders of an earlier version are renamed before anything reads or writes one.
    // A Patina that still runs on them keeps them: the request of this start goes to it, as
    // before the upgrade, and this start ends (it must not read the old folders).
    if first_start::run()
        .problems
        .iter()
        .any(|(_, problem)| *problem == first_start::Problem::Running)
    {
        if instance::uses_socket(toggle, new_instance, true) {
            let _ = instance::start(if toggle {
                instance::Command::ToggleDropdown
            } else {
                instance::Command::OpenWindow
            });
        }
        std::process::exit(1);
    }
    // The system policy is read once, before anything it limits starts.
    policy::init();
    rights_app::init();
    // The settings decide whether a running Patina takes this start, and the interface scale.
    let early = config::config_path().map(|path| config::load_from(&path).settings);
    // A second start hands its request to the running Patina before it writes anything (log,
    // crash reports) and ends.
    let mut socket = None;
    let mut standalone = None;
    let single_instance = early
        .as_ref()
        .is_none_or(|settings| settings.general.single_instance);
    if instance::uses_socket(toggle, new_instance, single_instance) {
        let command = if toggle {
            instance::Command::ToggleDropdown
        } else {
            instance::Command::OpenWindow
        };
        match instance::start(command) {
            instance::Role::Forwarded => return Ok(()),
            instance::Role::Primary(server) => socket = Some(server),
            instance::Role::Standalone(reason) => standalone = Some(reason),
        }
    }
    // The crash report and the log come first, so that problems of everything below are caught.
    let state_dir = logging::state_dir();
    logging::init(state_dir.as_deref());
    crashlog::install(state_dir.clone());
    #[cfg(debug_assertions)]
    debug_panic::arm();
    if let Some(dir) = &state_dir {
        crashlog::prune(dir, crashlog::KEEP_FILES);
    }
    // Keep the startup-notification token for our own window, but do not pass
    // it on to child processes.
    startup::remember_token();
    session::clear_startup_env();
    // Software rendering when the setting or the last start asks for it; also before any
    // thread (see `render_mode`). The run marker counts only for the Patina that will own the
    // session (its lock is free).
    let last_drew = state_dir
        .as_deref()
        .filter(|_| {
            session_state::default_file().is_none_or(|file| session_state::lock_is_free(&file))
        })
        .and_then(recovery::read_marker)
        .map(|marker| marker.drawn);
    render_mode::apply(render_mode::choose(
        early
            .as_ref()
            .is_some_and(|settings| settings.appearance.software_rendering),
        std::env::var_os(render_mode::ENV).as_deref(),
        last_drew,
    ));
    // The interface scale decides the window sizes below, so it is read first.
    if let Some(settings) = &early {
        theme::dim::set_ui_scale(settings.appearance.ui_scale);
        logging::set_setting(settings.general.log_level);
        // Whether windows are created see-through is decided once, before the first one.
        theme::surface::start(
            settings.appearance.background_opacity,
            settings.appearance.blur,
        );
    }
    if let Some(reason) = standalone {
        log::info!("single instance: this Patina runs on its own ({reason})");
    }
    // SIGTERM and SIGHUP end Patina like closing its last window (session, recordings).
    if let Err(err) = quit_signal::install() {
        log::warn!("signals end Patina without saving: {err}");
    }
    // Later starts hand their requests to this Patina (`Message::Instance`).
    let serving = socket.is_some();
    let socket = socket.map(|server| {
        log::info!("single instance: later starts open their windows here");
        instance::serve_app(server)
    });
    // A daemon: the app opens and closes its windows itself (`App::open_window`) and ends when
    // the last tab is closed.
    let mut app = iced::daemon(
        move || App::new(toggle, no_plugins, serving),
        App::update,
        App::view_of,
    );
    for font in fonts::FONT_FILES {
        app = app.font(font);
    }
    let result = app
        .default_font(fonts::UI_FONT)
        .title(App::title_of)
        .theme(App::theme_of)
        .style(App::style_of)
        .subscription(App::subscription)
        .run();
    // Later starts run on their own from now on (nothing here would open their windows).
    drop(socket);
    modules::secrets::access::stop();
    // A clean end: the next start offers nothing (see `recovery.rs`). Only then may the next
    // Patina take over the session.
    if result.is_ok() {
        recovery::finish_clean();
    }
    session_state::release();
    // The window is gone and every recording has been told to finish: a writer that is
    // still busy (a slow disk) gets a little longer, so the last lines are not lost.
    if !recorder::wait_for_writers(EXIT_WAIT_FOR_RECORDINGS) {
        log::warn!("a recording was still being written when Patina ended");
    }
    end_now(result)
}

/// Ends the process without the exit destructors of the C libraries in it. Detached threads
/// (requests, plugins, devices, the meter) may still run and would meet libraries torn down
/// under them: AWS-LC aborts a thread that takes its first random number after its
/// destructor, unloaded GPU or NVML code faults. Everything of Patina is saved by now.
fn end_now(result: iced::Result) -> ! {
    use std::io::Write;
    let code = i32::from(result.is_err());
    if let Err(error) = result {
        eprintln!("Error: {error:?}");
    }
    log::logger().flush();
    let _ = std::io::stdout().flush();
    let _ = std::io::stderr().flush();
    // SAFETY: `_exit` only ends the process; nothing of it runs afterwards.
    unsafe { libc::_exit(code) }
}

/// `content` on the window colour where the window itself is cleared to nothing (see-through
/// panes, see `theme::surface`), so bars and banners stay opaque; else `content` as it is.
fn on_window<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let content = content.into();
    if !theme::surface::see_through() {
        return content;
    }
    container(content)
        .width(Length::Fill)
        .style(|_| container::Style {
            background: Some(iced::Background::Color(theme::tokens().window)),
            ..container::Style::default()
        })
        .into()
}

/// The requests of later starts of Patina.
fn instance_requests() -> impl iced::futures::Stream<Item = Message> {
    instance::requests().map(Message::Instance)
}

fn quit_signals() -> impl iced::futures::Stream<Item = Message> {
    quit_signal::messages().map(|()| Message::QuitSignal)
}

/// How long the end of the process waits for recordings that are still being written.
const EXIT_WAIT_FOR_RECORDINGS: Duration = Duration::from_secs(5);

/// A terminal together with its drawing cache.
struct Pane {
    id: PaneId,
    session: Session,
    cache: Cache,
    /// Title set by the shell (sanitised); empty = default title.
    title: String,
    /// Last reported size of the drawing area in pixels (for zooming, also in hidden tabs).
    area: Size,
    /// Search bar while it is open.
    search: Option<SearchState>,
    /// Name set by the user; replaces the shell's title in the tab and window title.
    name: Option<String>,
    /// Inline rename input while it is open.
    rename: Option<RenameState>,
    /// Started with its own program (a group member such as `ssh`), not the shell.
    launched: bool,
    /// The host connection the pane was started for (`None`: a shell or another
    /// program). Such a pane can stay open when it ends and be reconnected.
    launch: Option<connection::Launch>,
    /// Started with Patina's shared ssh connection options (see `sshmux.rs`).
    shared: bool,
    /// Whether the pane's process runs; only panes with a `launch` are ever
    /// anything but `Running`.
    status: connection::Status,
    /// The pane's target is a live host: marked in the view, and dangerous
    /// commands ask first (see `App::broadcast_send`).
    live: bool,
    /// Host the pane is connected to (opened through `open_hosts`; without the
    /// user). `live` is evaluated again from it when the live pattern changes.
    host: Option<String>,
    /// The user's note about `host`, shown in the header row (see `notes_app.rs`).
    note: Option<String>,
    /// The host info card over the pane while it is open (see `host_info_app.rs`).
    info: Vec<host_info::Entry>,
    /// Best-effort copy of the command line typed into this pane, fed with the
    /// bytes actually sent to it (see `guard::LineBuffer`).
    line: guard::LineBuffer,
    /// The broadcast it takes part in (see `broadcast_app.rs`); `None` at the start.
    ring: Option<crate::modules::broadcast::ring::Ring>,
    /// Left out of its broadcast (still a member, muted).
    broadcast_excluded: bool,
    /// The ssh/tsh connection last seen in the foreground (recorded in the host
    /// history once per connection).
    connection: Option<picker::Seen>,
    /// A program other than the shell runs in the foreground (see `Pane::watch_foreground`):
    /// whether it is an ssh/tsh connection.
    foreground: Option<bool>,
    /// The file and the start hint of the recording of this pane's output, while one runs
    /// (the recording itself lives in the session).
    recording: Option<RecordingInfo>,
    /// Whether its evidence log was started automatically in this session (see `evidence_app.rs`).
    auto_record: modules::case::evidence_app::AutoRecord,
    /// The temporary file a scrollback viewer shows (deleted with the pane).
    view_file: Option<scrollback_io::TempFile>,
    /// Lines marked in the scrollback (see `bookmarks.rs`). A `RefCell` because the canvas,
    /// which draws from `&Pane`, follows them; only the GUI thread touches it.
    bookmarks: std::cell::RefCell<bookmarks::Bookmarks>,
    /// Name of the profile the shell was started with (`None`: a host pane or another program).
    profile: Option<String>,
    /// The `user@host` its prompts showed (see `userhost.rs`): only colours and the header row.
    prompt: userhost::Tracker,
    /// Output arrived that `prompt` has not looked at yet (the pane's tab was hidden, the
    /// terminal was busy, or the grid was resized): looked at when the tab is shown, and in
    /// the visible tab by a short timer that only runs while a pane is due (`PromptTick`).
    prompt_due: bool,
    /// A command started with Enter at a prompt without the shell integration's marks: its
    /// end is the next prompt (see `done_notice.rs`). Such a pane's prompt is followed in a
    /// hidden tab too.
    done_watch: Option<done_notice::Watch>,
    /// Its command blocks' state in the app (guessed blocks, see `modules/blocks/app.rs`).
    blocks: modules::blocks::app::PaneBlocks,
    /// Window position of the drawing area's top-left corner, set when it is drawn (`None`:
    /// not drawn yet). The keyboard opens the context menu at the text cursor from it.
    origin: std::cell::Cell<Option<iced::Point>>,
    /// When the visual bell last lit the pane up (it lights up for `BELL_FLASH`, at most
    /// once per `BELL_COOLDOWN`).
    bell_at: Option<Instant>,
    /// The progress its program reported, and when (extra "Progress in the tab").
    progress: Option<(progress::Progress, Instant)>,
    /// Points its text is larger (or smaller) than the window's ("Zoom panes with Ctrl+mouse
    /// wheel"; not saved), and the cell size for that (`None` without a zoom of its own).
    zoom: i8,
    own_metrics: Option<CellMetrics>,
    /// The name of the SSH tunnel whose console the pane is (see `tunnel_app.rs`).
    tunnel: Option<String>,
    /// The network or a VPN went away while the pane's connection ran: it may be broken (a bar
    /// offers Reconnect; see `netwatch.rs`).
    net_warning: Option<netwatch::Cause>,
    /// The input editor below the terminal while it is switched on (see `editor_app.rs`).
    editor: Option<editor_app::PaneEditor>,
    /// The tmux pane it shows (see `tmux_app.rs`): no process of its own, tmux sizes it.
    tmux: Option<tmux_app::PaneRef>,
    /// The pane's shell runs in the VPN namespace of this profile (see `vpn_app.rs`).
    vpn: Option<vpn_app::PaneVpn>,
    /// Git info of its folder in the header row (see `git_app.rs`).
    git: git_app::PaneGit,
    /// Its connection checks: badge, card, the run under way (see `modules/checks/app.rs`).
    checks: modules::checks::app::PaneChecks,
    /// The coding agent in its foreground, and after a restart the offer to resume one (see
    /// `modules/agents/app.rs`).
    agent: modules::agents::detect::PaneAgent,
    /// The plugin pane type it shows instead of a terminal (see `plugin_app/panes.rs`): its
    /// session is idle and never runs.
    plugin_view: Option<Box<plugin_app::PaneOpen>>,
    /// The kind and state of a pane this build does not draw (see `pane_kinds.rs`).
    foreign: Option<pane_kinds::Foreign>,
}

/// What the app remembers of a recording: where it goes and the hint shown at its start.
struct RecordingInfo {
    path: PathBuf,
    /// The notice shown when it started (taken away again when it ends).
    started_notice: String,
}

/// A tab with its own split panes.
struct Tab {
    id: TabId,
    panes: pages::Panes<Pane>,
    /// The host group the tab belongs to; broadcast spans all tabs of a group.
    group: Option<group::GroupTag>,
    /// Fixed title for the tab strip (group tabs: "name (1/2)"); otherwise the focused pane decides.
    title: Option<String>,
    /// The broadcast input line at the bottom of the tab while it is open.
    input_line: Option<crate::modules::broadcast::ring::InputLine>,
    /// A long command ended here while the tab was in the background (cleared when it is shown).
    finished: Option<notify::TabMark>,
    /// Pinned: narrow, among the pinned tabs at the left of the strip.
    pinned: bool,
    /// Name given by the user; replaces the automatic title in the strip.
    name: Option<String>,
    /// Colour the user marked the tab with.
    color: Option<session_state::TabColor>,
    /// Closing the tab (and the window) asks first.
    protected: bool,
    /// The saved layouts this tab was opened from or saved into. With "On start: Both" the
    /// session leaves out the tabs of the start layout: it brings them back itself.
    layouts: Vec<layouts::LayoutId>,
    /// The bell rang in one of its panes while it was in the background (cleared when shown).
    bell: bool,
    /// The tmux window it shows (see `tmux_app.rs`): tmux arranges its panes, and it is kept
    /// nowhere (session, layouts, closed tabs).
    tmux: Option<tmux_app::TabRef>,
    /// A tab of another device: the read-only tab of a pane it shares (see
    /// `remote/share/app.rs`) or one of its kept shells (`remote/shells_app.rs`). Kept nowhere
    /// either.
    shared_view: bool,
}

impl Tab {
    /// Whether a pane of the tab takes part in a broadcast.
    fn broadcasting(&self) -> bool {
        self.panes.iter().any(|(_, pane)| pane.ring.is_some())
    }

    /// The broadcast the tab shows (header button, input line): that of its focused pane,
    /// else that of its first member.
    fn ring(&self) -> Option<crate::modules::broadcast::ring::RingId> {
        self.panes
            .get(self.focus())
            .and_then(|pane| pane.ring)
            .or_else(|| self.ordered_panes().find_map(|pane| pane.ring))
            .map(|ring| ring.id)
    }

    /// The panes in layout order.
    fn ordered_panes(&self) -> impl Iterator<Item = &Pane> {
        self.panes.iter().map(|(_, pane)| pane)
    }

    /// The focused pane's id.
    fn focus(&self) -> PaneId {
        self.panes.focus()
    }

    fn new(id: TabId, mut panes: pages::Panes<Pane>) -> Self {
        panes.set_tab(id);
        Self {
            id,
            panes,
            group: None,
            title: None,
            input_line: None,
            finished: None,
            pinned: false,
            name: None,
            color: None,
            protected: false,
            layouts: Vec::new(),
            bell: false,
            tmux: None,
            shared_view: false,
        }
    }

    /// Whether the session, the layouts and the copies of tabs keep the tab: not a tmux tab
    /// (tmux keeps it) nor the read-only tab of a pane another device shares.
    fn kept(&self) -> bool {
        self.tmux.is_none() && !self.shared_view
    }

    /// What the user set for the tab, as the session keeps it.
    fn options(&self) -> session_state::TabOptions {
        session_state::TabOptions {
            name: self.name.clone(),
            color: self.color,
            pinned: self.pinned,
            protected: self.protected,
        }
    }

    fn set_options(&mut self, options: session_state::TabOptions) {
        self.name = options.name;
        self.color = options.color;
        self.pinned = options.pinned;
        self.protected = options.protected;
    }
}

/// One window: its tabs and everything shown on top of them (menus, cards, confirmations).
/// Only the settings dialog is shared by all windows (see `App::settings_dialog`).
#[derive(Default)]
struct Win {
    /// Stays the same while the window exists (orders the windows: "Window 2").
    key: WinKey,
    /// The window on the screen (`None` in tests, which open none, and while the dropdown
    /// window is hidden).
    window: Option<iced::window::Id>,
    /// The dropdown window (`patina --toggle`; at most one): hidden, not closed, by its close
    /// button (see `dropdown.rs`).
    dropdown: bool,
    /// When the window last became the current one (`App::serial`): the most recent of the
    /// others becomes current when it closes.
    serial: u64,
    tabs: Vec<Tab>,
    /// Index of the visible tab in `tabs`.
    active: usize,
    /// Open context menu (right click), otherwise `None`.
    menu: Option<menu::State>,
    /// The plugins' entries of the open context menu (`menu::Message::Plugin` indexes them).
    menu_plugins: Vec<plugin_app::view::MenuEntry>,
    /// The entries modules brought to the open context menu (`menu::Message::Module` indexes them).
    menu_modules: Vec<modules::MenuEntry>,
    /// The menu of profiles at the "+" button while it is open.
    profile_menu: Option<profile_menu::State>,
    /// The broadcast menu at the broadcast button while it is open.
    broadcast_menu: Option<crate::modules::broadcast::menu::State>,
    /// The card that chooses the panes of a broadcast, while it is open.
    broadcast_pick: Option<crate::modules::broadcast::pick::State>,
    /// A card of the broadcast ("Save selection…"), while it is open.
    broadcast_card: Option<crate::modules::broadcast::app::Card>,
    /// Tab under the mouse pointer.
    hovered_tab: Option<TabId>,
    /// A tab pressed or dragged with the mouse.
    tab_drag: Option<tabdrag::Drag>,
    /// The menu of a tab (right click) while it is open.
    tab_menu: Option<tabmenu::State>,
    /// The inline name field of a tab while it is renamed.
    tab_rename: Option<(TabId, RenameState)>,
    /// The question before protected tabs are closed.
    pending_close: Option<tabmenu::PendingClose>,
    /// The question before a group action ends running connections (see `group_app.rs`).
    pending_group: Option<group::PendingGroup>,
    /// A pane being moved by its name (pressed, or dragged past the threshold).
    pane_drag: Option<panedrag::Drag>,
    window_width: f32,
    window_height: f32,
    maximized: bool,
    /// The size while not maximised (what the session keeps); the one before the last resize
    /// (a resize that maximises is undone in `normal_size` once it is known to be one).
    normal_size: Option<Size>,
    size_before: Option<Size>,
    /// Time of the last press on the empty title bar (double click).
    last_bar_press: Option<Instant>,
    /// Horizontal scroll offset of the tab strip.
    tab_scroll: f32,
    /// The open card asking for the values of a snippet's placeholders, otherwise `None`.
    snippet_card: Option<snippet_card::State>,
    /// The sidebar at the right edge (see `sidebar.rs`) and its runbooks panel.
    sidebar: sidebar::Slot,
    runbooks: runbooks_app::State,
    cockpit: cockpit_app::State,
    files: modules::files::app::State,
    /// The plugin sidebar view shown in this window (see `plugin_app/view.rs`).
    plugin_side: plugin_app::view::Side,
    /// The items of plugins in the top bar as the bar draws them (kept up to date by
    /// `plugin_sync_bars`).
    plugin_top: Vec<plugin_app::view::BarView>,
    /// Customise mode, while the window is in it (see `customize/`).
    customize: Option<customize::State>,
    /// The hover card of a plugin's mark under the pointer: the pane and the mark.
    plugin_card: Option<(PaneId, view::PluginMark)>,
    /// The card the plugin built for that mark, once it answered (see `plugin_app/marks.rs`).
    plugin_live: Option<plugin_app::marks::LiveCard>,
    /// The terminal pane that had the focus last (plugin answers type there while a plugin
    /// view has the focus, see `plugin_view_app.rs`).
    terminal_focus: Option<PaneId>,
    /// The AI chat of the window (see `ai/chat_app.rs`).
    ai: modules::ai::chat_app::State,
    /// The open card "Documentation from command blocks" (see `ai/docs_app.rs`).
    docs: Option<Box<modules::ai::docs_card::State>>,
    /// The AI agent of the window (see `ai/agent/`).
    agent: modules::ai::agent::State,
    /// The semantic search panel of the window (see `semsearch_app.rs`).
    search: semsearch_app::Panel,
    /// Files dropped on the window and the card of an upload (see `dnd_app.rs`).
    dnd: dnd_app::State,
    /// A multi-line paste into several panes waiting for confirmation.
    pending_paste: Option<crate::modules::broadcast::ring::PendingPaste>,
    /// Input with a dangerous command for live hosts, held back until confirmed.
    pending_run: Option<guard::PendingRun>,
    /// A link from a program (OSC 8) waiting for the answer to "open anyway?".
    link_confirm: Option<linkcard::Pending>,
    /// The link under the right click while the context menu is open (see `linkmenu.rs`).
    link_menu: Option<linkmenu::Target>,
    /// The marked IOC under the right click while the context menu is open (`ioc_marks.rs`).
    ioc_mark_menu: Option<modules::soc::ioc_marks_app::Target>,
    /// A snippet for other panes waiting for the answer to "insert anyway?".
    snippet_scope_confirm: Option<snippet_scope::Pending>,
    /// The open palette lists the snippets for other panes too (dimmed); off at every opening.
    snippets_show_hidden: bool,
    /// The broadcast input line of the visible tab has the keyboard focus (as far as
    /// we know: set when it is opened or typed in, cleared by clicks elsewhere).
    input_line_focused: bool,
    /// The open "Open hosts" dialog, otherwise `None`.
    host_dialog: Option<hostdialog::State>,
    /// The keyboard focus on the buttons of the notice, crash and update bars (`FocusBars`).
    bar_focus: Option<focus::Ring>,
    /// The row of the context menu the keyboard is on (an index into `menu::choices`).
    menu_highlight: Option<usize>,
    /// The keyboard focus of the open confirmation (live host or paste): Cancel or the
    /// default button, until Tab moves it.
    confirm_focus: focus::Ring,
    /// The open host quick picker, otherwise `None`.
    picker: Option<picker::Picker>,
    /// The open command palette, otherwise `None`.
    palette: Option<palette::State>,
    /// The open "Search in all panes" card, otherwise `None`.
    all_search: Option<allsearch::State>,
    /// The open job overview, otherwise `None`.
    jobs: Option<jobs::State>,
    /// The open "What's new" card, otherwise `None`.
    whats_new: Option<whatsnew::State>,
    /// The open overview of failed connections, otherwise `None`.
    failures: Option<failures::State>,
    /// The open list of SSH tunnels, otherwise `None`.
    tunnel_list: Option<tunnel_list::State>,
    /// The open card "Evidence logs", otherwise `None`.
    evidence_logs: Option<modules::case::evidence_list::State>,
    /// The open table view of a command block's output, otherwise `None`.
    table: Option<table_card::State>,
    /// The open secret card ("Secret details…"), otherwise `None`.
    secret_card: Option<modules::secrets::card::State>,
    /// The open comparison of two outputs ("Compare outputs"), otherwise `None`.
    outdiff: Option<outdiff_card::State>,
    /// The open decoder card (SOC tools), otherwise `None`.
    decoder: Option<modules::soc::decoder_card::State>,
    /// The open IOC card (SOC tools), otherwise `None`.
    iocs: Option<modules::soc::iocs_card::State>,
    /// The open card of watch mode (its form or its runs), otherwise `None`.
    watch_card: Option<watch_card::State>,
    /// The open card "Case file", otherwise `None`.
    case_card: Option<modules::case::card::State>,
    /// The open card "Timeline", otherwise `None`.
    timeline: Option<modules::soc::timeline_card::State>,
    /// The open card "Triage sets" (with a set's run), otherwise `None`.
    triage: Option<modules::soc::triage_card::State>,
    /// Transitions in flight (overlay appearance, tab hover and selection).
    anims: anim::Anims<anim::Key>,
    /// What the animations were last synchronised with (to spot what changed).
    anim_seen: AnimSeen,
    /// The window has the keyboard focus; the cursor does not blink otherwise.
    focused: bool,
    /// The items of the performance meter (empty while it is off; see `meter_app.rs`).
    meter_items: Vec<meter::Item>,
    /// The pills of the header the tab strip makes room for: the one of automatic rules and
    /// the one of the SSH tunnels (kept in step by `App::sync_header_pills`).
    header_pills: (Option<bool>, Option<titlebar::TunnelPill>),
    /// The meter's detail card is open in this window.
    meter_card: bool,
    /// Minimised by its own button (or as the window system said) until it gets the focus
    /// again: the meter pauses while no window is visible.
    minimised: bool,
    /// The short hint at the bottom of the window while it is shown (see `toast.rs`).
    toast: Option<toast::Toast>,
    /// "Focus follows the mouse": the pane the pointer came into, and when; it gets the
    /// focus once the pointer rested there for `FOCUS_FOLLOW_DELAY`.
    hover_focus: Option<(PaneId, Instant)>,
    /// A selection is being dragged with the mouse (from its start to the button's release).
    selecting: bool,
    /// While a selection is dragged past the edge of a pane: the pane and what its drag said
    /// (see `Selecting::Edge`); a timer scrolls the history.
    select_scroll: Option<(PaneId, i32, usize, alacritty_terminal::index::Side)>,
    /// Keys whose press reached programs using the kitty keyboard protocol, until their
    /// release (see `kitty_app.rs`).
    keys_down: Vec<kitty_app::KeyDown>,
}

impl Win {
    /// A window without tabs yet (the caller adds the first one), of the initial size.
    fn new(key: WinKey) -> Self {
        let size = scaled_size(INITIAL_SIZE);
        Self {
            key,
            window_width: size.width,
            window_height: size.height,
            focused: true,
            ..Self::default()
        }
    }
}

struct App {
    /// The window this message is for (between messages: the current window, `current`).
    w: Win,
    /// Every other window (see `App::make_acting`).
    parked: Vec<Win>,
    /// The window the user works in: the one that last got the focus or was opened last.
    current: WinKey,
    /// The key of the next window.
    next_win: u64,
    /// Counts the changes of the current window (see `Win::serial`).
    serial: u64,
    /// The window the settings dialog is shown in (there is only one dialog).
    settings_window: Option<WinKey>,
    /// A tab released outside its window, until the window it was dropped on shows.
    pending_tear: Option<windows::Tear>,
    /// The size of the screen of the window last opened (logical pixels; the dropdown
    /// window's size is a share of it).
    last_monitor: Option<Size>,
    /// The window system's scale factor as last asked (X11: places the dropdown window).
    last_scale: f32,
    /// The size and maximised state of the first window as the session saved them.
    boot_window: Option<(Size, bool)>,
    /// Pane IDs are unique across all tabs.
    next_id: PaneId,
    next_tab_id: TabId,
    /// Channel through which all sessions report their events.
    tx: UnboundedSender<(PaneId, Event)>,
    /// Fixed shell for new panes (tests only); otherwise `$SHELL`.
    shell: Option<Shell>,
    metrics: CellMetrics,
    /// State of the update banner.
    update: UpdateState,
    /// Version for which the user chose "Later" (until the next start).
    update_dismissed: Option<String>,
    /// Version installed by this instance. The running binary still reports the
    /// old version, so offers not newer than this one are not shown again.
    update_installed: Option<String>,
    /// "Check for updates now" in the settings (survives closing the dialog during a check).
    update_check: update_check::ManualCheck,
    /// The desktop's scheme as last asked, for panes whose profile says "follow the system"
    /// while the window itself does not (`None`: not asked yet).
    system_scheme: Option<colors::Scheme>,
    /// What recording folders are resolved from (the process environment; tests: temporary folders).
    recording_env: recorder::Env,
    /// When old recordings are cleaned up (see `sweep_recordings_if_due`).
    recording_sweep: recorder::SweepPlan,
    /// The closed tabs and panes that can be opened again (see `comfort_app.rs`).
    closed: reopen::History,
    /// What the scrollback viewer is found with (the process environment; tests: their own).
    view_env: scrollback_io::ViewEnv,
    /// Old temporary files of the scrollback viewer were swept in this run.
    view_swept: bool,
    logo: titlebar::Logo,
    /// The performance meter while it is switched on (see `meter_app.rs`).
    meter: Option<meter::Meter>,
    /// The installed plugins and their runtime (see `plugin_app/`).
    plugins: plugin_app::Plugins,
    /// The views of the preview panes by pane (see `modules/preview/app.rs`).
    previews: HashMap<PaneId, modules::preview::app::PreviewPane>,
    /// Last known keyboard modifier state.
    modifiers: Modifiers,
    /// File the layout is remembered in (`None`: do not remember).
    state_file: Option<std::path::PathBuf>,
    /// What was last written to `state_file` successfully (avoids pointless writes).
    last_saved: Option<session_state::Snapshot>,
    /// Last session save error that was logged (logs a repeated error only once).
    session_error: Option<String>,
    /// The commands and the shortcuts that run them (see `commands_app.rs`).
    keymap: Keymap,
    /// The modules, which are on, and what they add (see `modules/`).
    modules: modules::ModulesApp,
    /// The order of the bar items and the sides of the sidebars (`bars.toml`, see `customize/`).
    bars: customize::app::BarsApp,
    /// Tasks of commands that ran through the `Executor` (plugins, scripts), for `update`.
    command_tasks: Vec<Task<Message>>,
    /// The user's settings (see `config.rs`); changes go through `Message::SettingsChanged`.
    settings: config::Settings,
    /// Config file to save to and watch; no path disables both (tests).
    config_file: WatchedFile,
    /// `snippets.toml` (next to the config file) to save to and watch; no path disables both (tests).
    snippets_file: WatchedFile,
    /// `rules.toml` (next to the config file) to save to and watch; no path disables both (tests).
    rules_file: WatchedFile,
    /// The rule engine and what the rules remember while Patina runs (see `rules_app.rs`).
    rules: rules_app::RulesState,
    /// `tunnels.toml` (next to the config file) to save to and watch; no path disables both
    /// (tests).
    tunnels_file: WatchedFile,
    /// `workspaces.toml` (next to the config file) to save to and watch; no path disables both
    /// (tests).
    workspaces_file: WatchedFile,
    /// The name of the active workspace (see `workspaces_app.rs`); not kept across a restart.
    workspace: Option<String>,
    /// `layouts.toml` (next to the config file) to save to and watch; no path disables both (tests).
    layouts_file: WatchedFile,
    /// The folder of custom color scheme files (next to the config file) to watch; no path in
    /// tests. Its stamp covers the names, times and sizes of its files.
    themes_dir: WatchedFile,
    /// The values typed for each snippet's placeholders, for the next use (kept in memory only:
    /// never saved, never logged).
    snippet_values: HashMap<String, HashMap<String, String>>,
    /// Hints for the user (config problems, save errors) shown in the notice bar.
    notices: Vec<String>,
    /// Log highlighting: the IOC lists and the cache of row spans (see `loghl_app.rs`).
    loghl: loghl_app::State,
    /// IOC marks in the output: the cache of row marks (see `ioc_marks.rs`).
    ioc_marks: modules::soc::ioc_marks_app::State,
    /// The notices that came from the config file (the ones of its last read are in `notices` too):
    /// a reload replaces only these, so notices of other sources (themes, snippets, backups, save errors) stay.
    config_notices: Vec<String>,
    /// The crash report of the last run that has not been dismissed yet (see `crashlog.rs`).
    crash_hint: Option<PathBuf>,
    /// The restore offer after a crash and the renderer notice (see `recovery_app.rs`).
    recovery: recovery_app::State,
    /// When each pane's picture was last rebuilt during output (see `frame_pace.rs`).
    frame_pace: frame_pace::Pacer,
    /// Applied terminal settings: font family, cursor blink phase, session options.
    fx: terminal_settings::Effects,
    /// The open settings dialog, otherwise `None`.
    settings_dialog: Option<settings_ui::State>,
    /// Color scheme setting that is currently in effect (`None`: nothing applied yet).
    applied_scheme: Option<config::SchemeSetting>,
    /// "Follow system": when the desktop was last asked for its scheme, and whether that question is still out.
    scheme_asked: Option<Instant>,
    scheme_in_flight: bool,
    /// Applying the settings wants the desktop asked (in the background) at the end of this update.
    scheme_request: bool,
    /// The window is up: slow questions to the desktop are no longer asked on the UI thread.
    booted: bool,
    /// Later starts reach this Patina through the instance socket. Without it nothing could
    /// show a hidden dropdown window again, so the dropdown window never hides then.
    serving: bool,
    /// The pane last told that it has the focus (mode 1004, see `sync_focus_reports`); `None`
    /// while the window is not focused.
    focus_reported: Option<PaneId>,
    /// Shortcut overrides the current keymap was built from (`None`: nothing applied yet).
    applied_keys: Option<std::collections::BTreeMap<String, String>>,
    next_group_id: group::GroupId,
    /// The id of the next broadcast (see `broadcast_app.rs`).
    next_ring: u64,
    /// Click mode of the broadcast selection, in all windows (see `broadcast_pick.rs`).
    pick_click: Option<crate::modules::broadcast::pick::Clicks>,
    /// The saved broadcast selections and their file (see `broadcast_saved.rs`).
    selections: crate::modules::broadcast::saved::Store,
    /// The patterns typed for a broadcast in its selection, to prefill "Save selection…".
    ring_patterns: HashMap<crate::modules::broadcast::ring::RingId, Vec<String>>,
    /// The commands sent with the broadcast input line (see `broadcast_history.rs`).
    broadcast_history: crate::modules::broadcast::history::History,
    /// The commands sent with the input editor, per host (see `editor/history.rs`).
    editor_history: editor::history::History,
    /// The comparison of the outputs of broadcast input-line commands (see `compare_app.rs`).
    compare: compare_app::Compare,
    /// The output marked for "Compare outputs" (see `outdiff_app.rs`).
    output_mark: Option<outdiff_app::Mark>,
    /// The watches of watch mode, by pane (see `watch_app.rs`).
    watches: watch_app::Watches,
    /// The Git info's timer is wanted: something happened since its last look found nothing
    /// to do (see `git_app.rs`).
    git_look: bool,
    /// The password filler's offer and keyring (see `password_app.rs`).
    passwords: modules::filler::app::Passwords,
    /// Opens a web address; the real one starts the browser, tests put a fake in its place.
    link_opener: fn(&str) -> Result<(), String>,
    /// The palette entries run most recently (kept while Patina runs).
    palette_mru: palette::Mru,
    /// Presentation mode: on or off, its masking, its menu (see `present_app.rs`).
    present: present_app::State,
    /// Patina's recent copies, only in memory (see `modules/clipboard/app.rs`).
    clips: std::cell::RefCell<modules::clipboard::history::History>,
    /// `PATINA_NO_ANIMATIONS=1` was set at startup.
    anim_env_off: bool,
    /// What the system says about animations (`None`: not asked yet or no answer: allowed).
    system_animations: Option<bool>,
    /// When the system setting was last asked for.
    system_checked: Option<Instant>,
    /// Shows the "command finished" notifications (`notify-send`; tests record instead).
    notifier: Arc<dyn notify::Runner>,
    /// When notifications were sent last.
    notify_rate: notify::RateState,
    /// The endings the notice that a long command ended stands for (see `done_notice.rs`).
    done_batch: Option<done_notice::Batch>,
    /// Tests only: the program started for a host launch instead of ssh/tsh,
    /// after the command was built and validated as usual.
    #[cfg(test)]
    launch_program: Option<Shell>,
    /// The host connections that failed (memory only, see `failures.rs`).
    failures: failures::Failures,
    /// The case entries are added to (one for all windows, see `case_app.rs`).
    case: Option<modules::case::card::Open>,
    /// The user's host notes from `hosts.toml`, shown beside the hosts (see `notes_app.rs`).
    host_notes: Arc<hosts::lists::Notes>,
    /// Host info: notes and documentation links (see `host_info_app.rs`).
    host_info: Arc<Vec<host_info::Entry>>,
    /// `host-info.toml` (next to the config file), watched for hand edits; no path: none
    /// (tests).
    /// Every host: the ssh configuration, the typed-in hosts and the modules' (`inventory_app.rs`).
    inventory: inventory_app::InventoryApp,
    /// Export and import of the settings (see `transfer_app.rs`).
    transfer: transfer_app::State,
    /// The SSH tunnels that run, and their hidden consoles (see `tunnel_app.rs`).
    tunnels: tunnel_app::Tunnels,
    /// The VPN profiles and the start of a pane's VPN (see `vpn_app.rs`).
    vpn: vpn_app::State,
    /// Live sharing and remote access (see `remote/share/app.rs`).
    share: remote::share::app::State,
    /// Remote access: paired devices, pairing, confirmations (see `remote/devices/app.rs`).
    remote_devices: remote::devices::app::State,
    /// The relays, the direct path and this window's remote end (`relays.toml`).
    remote_paths: remote::paths::app::State,
    /// The kept shells of paired devices (see `remote/shells_app.rs`).
    remote_shells: remote::shells_app::State,
    /// The team libraries (see `library_app.rs`).
    library: library_app::State,
    /// Shells kept in the session service (persistent sessions, see `persist_app.rs`).
    persist: persist_app::State,
    /// Shared ssh connections of host panes (see `sshmux_app.rs`).
    mux: sshmux_app::State,
    /// Connection checks (see `modules/checks/app.rs`).
    checks: modules::checks::app::State,
    /// The tmux connections (see `tmux_app.rs`).
    tmux: tmux_app::Tmux,
    /// The AI assistant (see `ai/`).
    ai: modules::ai::Ai,
    /// The semantic search's index (see `semsearch_app.rs`).
    semsearch: semsearch_app::Shared,
    /// Patina Secrets: the vault, locked or unlocked (see `secrets/`).
    secrets: modules::secrets::vault::Secrets,
    /// Requests of scripts for secrets and their approval card (see `secret_access/`).
    secret_access: modules::secrets::access::app::State,
    /// The password managers of the Secrets page (see `secret_sources/`).
    secret_sources: modules::secrets::sources::Sources,
}

/// The state the animations were last started from.
#[derive(Default)]
struct AnimSeen {
    overlays: Vec<anim::Key>,
    hovered: Option<TabId>,
    active: TabId,
    /// Where the tabs were drawn last (strip coordinates), and whether a tab was dragged:
    /// the tabs slide to new places while a tab is dragged and when it is dropped.
    slots: Vec<(TabId, f32)>,
    dragging: bool,
    /// Until then a tab's hover changes without a fade: the window's focus or the pointer
    /// just left or came back (switching to another app animates nothing).
    hover_settles_until: Option<Instant>,
}

/// What the update banner is currently showing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum UpdateState {
    #[default]
    Idle,
    /// New version found; waiting for the user's decision.
    Available(updater::Available),
    /// Downloading, verifying and installing.
    Installing(updater::Available),
    /// Done; takes effect after a restart.
    Installed(String),
    Failed(String),
}

#[derive(Clone)]
enum Message {
    /// A message of the window `Id` (from its view or its events); dropped once it is closed.
    In(iced::window::Id, Box<Message>),
    /// The updater reports a newer version.
    UpdateFound(updater::Available),
    /// "Update now".
    UpdateAccept,
    /// "Later" or "Close".
    UpdateDismiss,
    /// Result of the installation (version or error text).
    UpdateFinished(Result<String, String>),
    /// Result of "Check for updates now" in the settings.
    UpdateCheckDone(Result<Option<updater::Available>, String>),
    /// Event from a session.
    Term(PaneId, TermEvent),
    /// The panes whose output came within a frame of their last picture are redrawn
    /// (see `frame_pace.rs`).
    FrameTick,
    /// Message from a view.
    View(PaneId, ViewEvent),
    /// Keyboard event of the window.
    Key(keyboard::Event),
    /// Text from the clipboard (or the primary selection) to paste.
    Paste(Option<String>),
    /// A divider was dragged with the mouse.
    /// What the shell widgets tell about the tree of the shown tab (see `pages_app`).
    Shell(shell::ShellMsg),
    Customize(customize::Msg),
    /// A click in a pane that is no terminal: it takes the focus.
    FocusPane(PaneId),
    /// Message from the context menu.
    Menu(menu::Message),
    /// Event from the title bar.
    Title(titlebar::Event),
    /// A choice in (or a click outside) the menu of profiles at the "+" button.
    ProfileMenu(profile_menu::Message),
    /// A choice in (or a click outside) the broadcast menu at the broadcast button.
    BroadcastMenu(crate::modules::broadcast::menu::Message),
    /// A choice in (or a click outside) the menu of the presentation mode button.
    PresentMenu(crate::modules::presentation::menu::Message),
    /// A message of the card that chooses the panes of a broadcast.
    BroadcastPick(crate::modules::broadcast::pick::Msg),
    /// A message of a broadcast card ("Save selection…", the comparison's result).
    BroadcastCard(crate::modules::broadcast::app::CardMsg),
    /// The comparison of a broadcast command's outputs (ticks, the background result).
    Compare(compare_app::Msg),
    /// Watch mode (ticks, its card, its bar's buttons; see `watch_app.rs`).
    Watch(watch_app::Msg),
    /// The password filler (keyring answers, its bar's buttons; see `password_app.rs`).
    Password(modules::filler::app::Msg),
    /// The left mouse button was released while a tab was being dragged.
    TabDragEnd,
    /// The pointer moved while a tab is pressed (window coordinates).
    TabDragMove(iced::Point),
    /// After a tab was released outside its window: the pointer is over a window (window
    /// coordinates), maybe the one the tab was dropped on.
    TearLanded(iced::Point),
    /// No window reported the pointer soon after a tab was released outside its window.
    TearTimeout,
    /// A later start of Patina asks for a window or the dropdown window (see `instance.rs`).
    Instance(instance::Request),
    /// The size of the screen of a window (logical pixels; `None`: unknown).
    Monitor(Option<Size>),
    /// The window system's scale factor of a window.
    ScaleFactor(f32),
    /// Time to hide the dropdown window that lost the focus (see `App::dropdown_blurred`).
    DropdownBlur,
    /// The menu of a tab.
    TabMenu(tabmenu::Message),
    /// The answer to the question before protected tabs are closed.
    CloseConfirm(tabmenu::CloseMsg),
    /// The answer to the question before a group action ends running connections.
    GroupConfirm(tabmenu::CloseMsg),
    /// A mouse button went down while a tab is renamed: did the field keep the focus?
    TabRenameClick,
    /// The text field that has the keyboard focus after that click.
    TabRenameFocus(Option<iced::widget::Id>),
    /// The button went down on a pane's name: a click or the start of a drag.
    PaneDragPress(PaneId),
    /// The pointer moved (window coordinates) while a pane name is pressed.
    PaneDragMove(iced::Point),
    /// The button was released while a pane name is pressed.
    PaneDragRelease,
    /// What the drop overlay of a pane sees under the pointer.
    PaneDrop(panedrag::Msg),
    /// The "maximised" pill was clicked: bring the other panes back.
    PaneRestore,
    /// The "REC" pill of a pane was clicked: stop recording its output.
    RecordingStop(PaneId),
    /// The card "Evidence logs" and its work in the background (see `evidence_app.rs`).
    Evidence(modules::case::evidence_app::Event),
    /// The table view of a command block's output (see `table_app.rs`).
    Table(table_card::Msg),
    /// The comparison of two outputs (see `outdiff_app.rs`).
    OutDiff(outdiff_card::Msg),
    /// The decoder card (see `decoder_app.rs`).
    Decoder(modules::soc::decoder_card::Msg),
    /// The IOC card (see `iocs_app.rs`).
    Iocs(modules::soc::iocs_card::Msg),
    /// The card "Documentation from command blocks" (see `ai/docs_app.rs`).
    Docs(modules::ai::docs_card::Msg),
    /// The card "Case file" and its work in the background (see `case_app.rs`).
    Case(modules::case::app::Event),
    Timeline(modules::soc::timeline_app::Event),
    Triage(modules::soc::triage_app::Event),
    /// The `user@host` pill of a pane was clicked: copy its host name.
    CopyPromptHost(PaneId),
    /// New window size.
    WindowResized(Size),
    /// Is the window maximised?
    Maximized(bool),
    /// Input in the search bar of a pane.
    Search(PaneId, SearchMsg),
    /// Escape and Alt+C, which the search bar's input field has already handled.
    SearchKey(keyboard::Event),
    /// Input in the rename field of a pane.
    Rename(PaneId, RenameMsg),
    /// The input editor of a pane: its field, its own keys (see `editor_app.rs`).
    Editor(PaneId, editor_app::Msg),
    /// The window manager asked to close the window.
    CloseRequested,
    /// SIGTERM or SIGHUP: save the session, finish the recordings and end (`quit_signal.rs`).
    QuitSignal,
    /// Regular chores: write the remembered layout if it changed, look for new ssh/tsh connections.
    Housekeeping,
    /// The check while the vault is unlocked: idle time and screen lock (see `secrets/`).
    SecretsTick,
    /// A script's request for secrets and its approval card (see `secret_access/`).
    SecretAccess(modules::secrets::access::app::Msg),
    /// The question card of the rights engine (see `rights_card.rs`).
    Rights(rights_card::Msg),
    /// Patina Secrets in the app: a background step finished, the reveal timer (see
    /// `secrets_app.rs`).
    Secrets(modules::secrets::app::Msg),
    /// New settings (from the settings dialog): stored, saved and applied (boxed: the
    /// settings are large and messages are moved around a lot; see `Message::settings_changed`).
    SettingsChanged(Box<config::Settings>),
    /// Time to check whether the config file was changed from outside.
    ConfigPoll,
    /// "Close" in the notice bar.
    NoticesDismiss,
    /// "Copy path" in the hint about the last crash.
    CrashHintCopy,
    /// "Close" in the hint about the last crash: remembers that the report was seen.
    CrashHintDismiss,
    /// A button of the restore offer after an unclean end (see `recovery_app.rs`).
    Recovery(recovery_app::Msg),
    /// The cursor blink timer fired.
    BlinkTick,
    /// The window gained (`true`) or lost the keyboard focus.
    WindowFocus(bool),
    /// New values of the performance meter.
    Meter(std::sync::Arc<meter::Snapshot>),
    /// A click beside the meter's detail card.
    MeterCardClose,
    /// Whether the window is minimised, as the window system answers (`None`: it does not say).
    Minimised(Option<bool>),
    /// The mouse pointer left the window (also when another app or the desktop takes it).
    PointerLeft,
    /// Message from the settings dialog.
    Settings(settings_ui::Message),
    /// A click while the settings dialog is open: find out whether a text field has the focus now.
    SettingsClick,
    /// Broadcast badge, input line or paste confirmation.
    Broadcast(crate::modules::broadcast::ring::Msg),
    /// Message from the "Open hosts" dialog.
    HostDialog(hostdialog::Msg),
    /// Message from the host quick picker.
    Picker(picker::Msg),
    /// The host notes were read again (see `notes_app.rs`).
    HostNotes(Arc<hosts::lists::Notes>),
    /// The host info card or a link of it (see `host_info_app.rs`).
    HostInfo(host_info_app::Msg),
    /// Message from the command palette.
    Palette(palette::Msg),
    /// Message from the "Search in all panes" card.
    AllSearch(allsearch::Msg),
    /// Message from the job overview (and its timer).
    Jobs(jobs::Msg),
    /// Coding agents in panes: their timer and the resume bar (see `modules/agents/app.rs`).
    Agents(modules::agents::app::Msg),
    Vpn(vpn_app::Msg),
    /// Live sharing and remote access (see `remote/share/app.rs`).
    Share(remote::share::app::Msg),
    /// Remote access: paired devices (see `remote/devices/app.rs`).
    RemoteDevices(remote::devices::app::Msg),
    RemotePaths(remote::paths::app::Msg),
    RemoteShells(remote::shells_app::Msg),
    Library(library_app::Msg),
    /// `message` for the window `key` (the answer of work it started); dropped if it is gone.
    For(windows::WinKey, Box<Message>),
    /// The pause after typing in "Search in all panes" is over (the search's number).
    AllSearchRun(u64),
    /// The results of a search in all panes (`None`: no longer wanted).
    AllSearchDone(Option<std::sync::Arc<allsearch::Results>>),
    /// Message from the snippet card (the placeholder values).
    SnippetCard(snippet_card::Msg),
    /// Message of the sidebar and its panels (see `sidebar.rs`).
    Sidebar(sidebar::Msg),
    /// A preview pane (see `modules/preview/app.rs`).
    Preview(PaneId, modules::preview::app::Msg),
    /// The timer that follows the end of a log shown in a preview pane.
    PreviewTick,
    LinkCard(linkcard::Msg),
    /// A confirmed `file://` link was checked and opened, or refused, on a background thread.
    FileLinkOpened(links::FileOpen),
    /// Answer to the question before a snippet goes to panes it is not meant for.
    SnippetScope(snippet_scope::Msg),
    /// Message from the "What's new" card.
    WhatsNew(whatsnew::Msg),
    /// Message from the overview of failed connections.
    Failures(failures::Msg),
    /// Answer of the confirmation before a dangerous command on live hosts.
    Guard(guard::Msg),
    /// Files dropped on a pane and the card of their upload (see `dnd_app.rs`).
    Dnd(dnd_app::Msg),
    /// Loading, answers and the tick of the plugins (see `plugin_app/`).
    Plugin(plugin_app::Msg),
    /// A finished export or import of the settings (see `transfer_app.rs`).
    Transfer(transfer_app::Msg),
    /// A button of the bar of an ended or disconnected connection.
    Connection(connection::Msg),
    /// The list of SSH tunnels, a console's bar: start, stop, show (see `tunnel_app.rs`).
    Tunnel(tunnel_list::Msg),
    /// Shared ssh connections: disconnecting one, the answers of `ssh -O` (see `sshmux_app.rs`).
    Sharing(sshmux_app::Msg),
    /// A tunnel starts or stops: time to look at it again.
    TunnelTick,
    /// What a tmux connection reports (see `tmux_app.rs`).
    Tmux(tmux_app::Msg),
    /// A look at the network (routes, VPNs) while tunnels or host connections run.
    NetProbed(Option<netwatch::NetState>),
    /// Frame tick while a transition is in flight.
    AnimTick,
    /// Time to look at output that open searches have not covered yet.
    SearchTick,
    /// Time to look again at prompts a busy terminal kept from being read (`Pane::prompt_due`).
    PromptTick,
    /// Time to look whether the short hints of the windows are over (see `toast.rs`).
    ToastTick,
    /// A click on the short hint of the window.
    ToastDismiss,
    /// A click on the notice that a long command ended: shows its pane.
    ToastJump(PaneId),
    /// Time to end the flashes of the visual bell that are over.
    BellTick,
    /// Time to look whether the pointer rested on a pane long enough to focus it.
    FocusFollowTick,
    /// A step of the history scrolling of a selection dragged past a pane's edge.
    SelectScrollTick,
    /// "Follow system" is active and there is no portal to listen to: time to ask the desktop again.
    SchemeTick,
    /// The desktop's answer to a question (`None`: no answer).
    SchemeDetected(Option<colors::Scheme>),
    /// The desktop portal reported the desktop's scheme (without a question).
    SchemeChanged(colors::Scheme),
    /// The system's animation setting (`None`: no answer).
    SystemAnimations(Option<bool>),
    /// A command finished in a pane (needs the shell integration): what ran, how it ended
    /// and how long it took. Long ones out of sight notify (see `done_notice.rs`).
    CommandFinished {
        pane: PaneId,
        info: blocks::FinishedBlock,
    },
    /// A button or click in the header of a command block (see `modules/blocks/header.rs`).
    BlockHeader {
        pane: PaneId,
        block: blocks::BlockId,
        op: modules::blocks::header::Op,
    },
    /// "Save output to a file" wrote the file (its path), or why not; whether the text was cut
    /// to the first 10 MB.
    BlockSaved(Result<PathBuf, String>, bool),
    /// "Save scrollback" wrote the file (its path), or why not; whether the text was cut to
    /// the newest 64 MB.
    ScrollbackSaved(Result<PathBuf, String>, bool),
    /// The rule engine (see `rules_app.rs`).
    Rules(rules_app::Msg),
    /// Git info of local panes (see `git_app.rs`).
    Git(git_app::Msg),
    /// Connection checks of host panes (see `modules/checks/app.rs`).
    Checks(modules::checks::app::Msg),
}

impl Message {
    /// `SettingsChanged` with `settings`.
    fn settings_changed(settings: config::Settings) -> Self {
        Message::SettingsChanged(Box::new(settings))
    }
}

/// The events of the terminal core that matter to the GUI.
#[derive(Clone)]
enum TermEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    PtyWrite(String),
    ColorRequest(usize, Arc<dyn Fn(Rgb) -> String + Send + Sync>),
    TextAreaSizeRequest(Arc<dyn Fn(WindowSize) -> String + Send + Sync>),
    /// The process ended, with its exit code if alacritty reported one (`None`
    /// after a signal, and for the second, plain `Exit` event).
    Exit(Option<i32>),
    /// The bell rang (once until the pane handled it, see `Session::bell_handled`).
    Bell,
}

/// Step when changing the font size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zoom {
    In,
    Out,
    Reset,
}

impl App {
    /// The app as it starts; `toggle`: `patina --toggle` started it (the dropdown window shows);
    /// `no_plugins`: the safe mode (`--no-plugins`), no plugin is loaded.
    /// `serving`: later starts reach this Patina (the instance socket is up).
    fn new(toggle: bool, no_plugins: bool, serving: bool) -> (Self, Task<Message>) {
        let config_path = config::config_path();
        // The custom color schemes first: the settings refer to them by id.
        let theme_notices =
            themefile::reload(config_path.as_deref().map(themefile::beside).as_deref());
        let mut report = config_path
            .as_deref()
            .map_or_else(config::LoadReport::default, config::load_from);
        let config_notices = report.notices.clone();
        report.notices.splice(0..0, theme_notices);
        let restore = report.settings.general.restore_session;
        log::info!(
            "Patina {} started ({}, scheme {}, language {}, session restore {})",
            env!("CARGO_PKG_VERSION"),
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                "Wayland"
            } else {
                "X11"
            },
            report.settings.appearance.scheme.id(),
            report.settings.general.language.id(),
            if restore { "on" } else { "off" }
        );
        if !report.notices.is_empty() {
            log::warn!(
                "{} problem(s) in the config file; the affected values use their defaults",
                report.notices.len()
            );
        }
        let (state_file, session_lock) = claim_session(session_state::default_file());
        // Only the Patina that holds the session lock keeps the run marker (see `recovery.rs`).
        let owner = state_file.is_some() && session_lock.is_some();
        let (mut app, task) =
            Self::build_as(None, config_path, report, state_file, restore, serving);
        // Held until `main` has recorded the clean end (see `session_state::hold`).
        if let Some(lock) = session_lock {
            session_state::hold(lock);
        }
        if owner {
            app.begin_recovery();
        }
        app.config_notices = config_notices;
        log::info!("{}", policy::log_line());
        for notice in first_start::notices()
            .into_iter()
            .chain(policy::notices())
            .chain(rights_app::notices())
        {
            app.add_notice(notice);
        }
        #[cfg(debug_assertions)]
        let (app, task) = app.debug_group(task);
        #[cfg(debug_assertions)]
        let app = app.debug_settings_page();
        let mut app = app;
        // The system's animation setting is asked once now, in the background.
        let system = app.check_system_animations(Instant::now());
        // The first window; the launcher's startup notification ends once it exists.
        let (size, maximized) = app
            .boot_window
            .unwrap_or((scaled_size(INITIAL_SIZE), false));
        let (id, open) = iced::window::open(Self::window_settings(size));
        app.w.window = Some(id);
        (app.w.window_width, app.w.window_height) = (size.width, size.height);
        app.w.normal_size = Some(size);
        let open = open.then(move |id| {
            Task::batch([
                startup::finish_for(id),
                Self::ask_monitor(id),
                if maximized {
                    iced::window::maximize(id, true)
                } else {
                    Task::none()
                },
            ])
        });
        #[cfg(debug_assertions)]
        let open = Task::batch([open, app.debug_windows()]);
        let toggle = if toggle {
            Self::toggle_at_start()
        } else {
            Task::none()
        };
        let plugins = app.start_plugins(no_plugins);
        #[cfg(debug_assertions)]
        let plugins = Task::batch([plugins, app.debug_plugin_file()]);
        let library = app.library_start();
        (
            app,
            Task::batch([task, open, system, toggle, plugins, library]),
        )
    }

    /// Debug builds only: `PATINA_DEBUG_PLUGIN_FILE=<file>` opens the install review of that
    /// plugin file at start, as if it was dropped on the window (screenshots in a headless session).
    #[cfg(debug_assertions)]
    fn debug_plugin_file(&mut self) -> Task<Message> {
        match std::env::var_os("PATINA_DEBUG_PLUGIN_FILE") {
            Some(file) => self.plugin_dropped(PathBuf::from(file)),
            None => Task::none(),
        }
    }

    /// Debug builds only: `PATINA_DEBUG_WINDOWS=n` opens n windows at start (screenshots in a
    /// headless session).
    #[cfg(debug_assertions)]
    fn debug_windows(&mut self) -> Task<Message> {
        let count: usize = std::env::var("PATINA_DEBUG_WINDOWS")
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(1);
        let opened: Vec<_> = (1..count.min(windows::MAX_WINDOWS))
            .map(|_| self.open_window(None))
            .collect();
        let current = self.current;
        self.make_acting(current);
        Task::batch(opened)
    }

    /// Debug builds only: `PATINA_DEBUG_PAGE=appearance` (or another page name) opens the settings on
    /// that page at start, for screenshots in a headless session.
    #[cfg(debug_assertions)]
    fn debug_settings_page(mut self) -> Self {
        let wanted = std::env::var("PATINA_DEBUG_PAGE")
            .ok()
            .map(|name| name.to_ascii_lowercase());
        let page = wanted.and_then(|name| {
            settings_ui::Category::ALL
                .into_iter()
                .find(|category| format!("{category:?}").to_ascii_lowercase() == name)
        });
        if let Some(category) = page {
            self.open_settings();
            let _ = self.settings_message(settings_ui::Message::Select(category));
        }
        self
    }

    /// Debug builds only: `PATINA_DEBUG_GROUP="name:n"` opens a group of n `sh` panes.
    #[cfg(debug_assertions)]
    fn debug_group(mut self, task: Task<Message>) -> (Self, Task<Message>) {
        let spec = std::env::var("PATINA_DEBUG_GROUP").ok();
        let Some((name, members)) = spec.as_deref().and_then(group::debug_members) else {
            return (self, task);
        };
        let opened = self.open_group(
            name,
            members,
            group::DEFAULT_PER_TAB,
            group::Layout::Distributed,
            true,
        );
        (self, Task::batch([task, opened]))
    }

    /// Starts with a specific shell (`None`: `$SHELL`), default settings and no config file.
    #[cfg(test)]
    fn with_shell(shell: Option<Shell>) -> (Self, Task<Message>) {
        Self::build(shell, None, config::LoadReport::default(), None, true)
    }

    /// Like `with_shell`, with an explicit session file; `restore` decides whether
    /// the remembered layout is rebuilt (otherwise one fresh tab opens).
    #[cfg(test)]
    fn with_state(
        shell: Option<Shell>,
        state_file: Option<PathBuf>,
        restore: bool,
    ) -> (Self, Task<Message>) {
        Self::build(
            shell,
            None,
            config::LoadReport::default(),
            state_file,
            restore,
        )
    }

    /// Like `with_state`, for a Patina that later starts cannot reach (no instance socket).
    #[cfg(test)]
    fn unreachable_with_state(
        shell: Option<Shell>,
        state_file: Option<PathBuf>,
    ) -> (Self, Task<Message>) {
        let report = config::LoadReport::default();
        Self::build_as(shell, None, report, state_file, true, false)
    }

    /// Like `with_state`, with the given settings (no config file); `restore` comes from them.
    #[cfg(test)]
    fn with_settings(
        shell: Option<Shell>,
        state_file: Option<PathBuf>,
        settings: config::Settings,
    ) -> (Self, Task<Message>) {
        let restore = settings.general.restore_session;
        let report = config::LoadReport {
            settings,
            notices: Vec::new(),
        };
        Self::build(shell, None, report, state_file, restore)
    }

    /// `build_as` for a Patina that later starts reach (tests).
    #[cfg(test)]
    fn build(
        shell: Option<Shell>,
        config_path: Option<PathBuf>,
        report: config::LoadReport,
        state_file: Option<PathBuf>,
        restore: bool,
    ) -> (Self, Task<Message>) {
        Self::build_as(shell, config_path, report, state_file, restore, true)
    }

    fn build_as(
        shell: Option<Shell>,
        config_path: Option<PathBuf>,
        report: config::LoadReport,
        state_file: Option<PathBuf>,
        restore: bool,
        serving: bool,
    ) -> (Self, Task<Message>) {
        let (app, rx, windows) =
            Self::build_parts(shell, config_path, report, state_file, restore, serving);
        let events = rx.filter_map(|(id, event): (PaneId, Event)| async move {
            term_event(event).map(|event| Message::Term(id, event))
        });
        (app, Task::batch([Task::stream(events), windows]))
    }

    /// Like `with_settings`, and the receiver of the terminal events is handed out instead of
    /// being turned into a task (the stress tests feed them to `update` themselves).
    #[cfg(test)]
    fn with_events(
        shell: Option<Shell>,
        settings: config::Settings,
    ) -> (Self, mpsc::UnboundedReceiver<(PaneId, Event)>) {
        let restore = settings.general.restore_session;
        let report = config::LoadReport {
            settings,
            notices: Vec::new(),
        };
        let (app, rx, _) = Self::build_parts(shell, None, report, None, restore, true);
        (app, rx)
    }

    /// The app, the receiver of its terminal events and the task that opens the windows of
    /// the start layout and the restored session (see `build`).
    fn build_parts(
        shell: Option<Shell>,
        config_path: Option<PathBuf>,
        report: config::LoadReport,
        state_file: Option<PathBuf>,
        restore: bool,
        serving: bool,
    ) -> (
        Self,
        mpsc::UnboundedReceiver<(PaneId, Event)>,
        Task<Message>,
    ) {
        // Whether Patina has run before (a config or session file exists): decides the "What's new" card.
        let used_before = state_file.as_deref().is_some_and(Path::exists)
            || config_path.as_deref().is_some_and(Path::exists);
        let config::LoadReport {
            mut settings,
            mut notices,
        } = report;
        // The config file had no problem: its settings are the user's, not defaults in its place.
        let config_clean = notices.is_empty();
        // The snippets live in their own file next to the config file (none without one: tests).
        let snippets_path = config_path.as_deref().map(snippets::path_beside);
        let themes_dir = config_path.as_deref().map(themefile::beside);
        if let Some(path) = &snippets_path {
            match snippets::reload_from(path) {
                snippets::Reload::Loaded(loaded) => {
                    if let Some(line) = &loaded.log {
                        log::warn!("{line}");
                    }
                    settings.snippets = loaded.snippets;
                    notices.extend(loaded.notices);
                }
                snippets::Reload::Unusable(notice) => notices.push(notice),
                snippets::Reload::Missing => {}
            }
            notices.truncate(MAX_NOTICES);
        }
        // The rules too.
        let rules_path = config_path.as_deref().map(rules::file::path_beside);
        if let Some(path) = &rules_path {
            match rules::file::reload_from(path) {
                rules::file::Reload::Loaded(loaded) => {
                    if let Some(line) = &loaded.log {
                        log::warn!("{line}");
                    }
                    settings.rules = loaded.rules;
                    notices.extend(loaded.notices);
                }
                rules::file::Reload::Unusable(notice) => notices.push(notice),
                rules::file::Reload::Missing => {}
            }
            notices.truncate(MAX_NOTICES);
        }
        // The SSH tunnels too.
        let tunnels_path =
            tunnel_app::load_at_start(config_path.as_deref(), &mut settings, &mut notices);
        notices.truncate(MAX_NOTICES);
        // The workspaces too.
        let workspaces_path =
            workspaces_app::load_at_start(config_path.as_deref(), &mut settings, &mut notices);
        notices.truncate(MAX_NOTICES);
        // The VPN profiles too.
        let vpn = vpn_app::State::at(config_path.as_deref(), &mut notices);
        notices.truncate(MAX_NOTICES);
        // The paired devices of the remote access too.
        let remote_devices = remote::devices::app::State::at(&mut notices, None);
        let remote_paths = remote::paths::app::State::at(config_path.as_deref(), &mut notices);
        notices.truncate(MAX_NOTICES);
        let share = remote::share::app::State::new(
            remote_devices.registry(),
            remote_paths.links(remote_devices.registry()),
        );
        // The saved layouts too (the name of the start layout is in the config file).
        let layouts_path = config_path.as_deref().map(layouts::path_beside);
        let mut inventory = inventory_app::InventoryApp::open(
            config_path
                .as_deref()
                .map(|path| path.with_file_name(inventory_store::FILE)),
            inventory_import::Roots::real(),
        )
        .publishing();
        notices.extend(inventory.take_notices());
        let modules = modules::ModulesApp::open(
            config_path
                .as_deref()
                .map(|path| path.with_file_name(modules::store::FILE)),
        );
        notices.extend(modules.notices().iter().cloned());
        let bars = customize::app::BarsApp::open(
            config_path
                .as_deref()
                .map(|path| path.with_file_name(bars_store::FILE)),
        );
        notices.extend(bars.notices().iter().cloned());
        let mut keymap = Keymap::default();
        notices.extend(modules.apply(&mut keymap));
        titlebar::set_presentation_button(modules.is_enabled("presentation"));
        titlebar::set_broadcast_button(modules.is_enabled("broadcast"));
        // Scripts ask this Patina for secrets (`Message::SecretAccess`), unless another one
        // serves or the module is off.
        if modules.is_enabled(modules::secrets::ID) {
            modules::secrets::access::serve();
        }
        if let Some(path) = &layouts_path {
            match layouts::reload_from(path) {
                layouts::Reload::Loaded(loaded) => {
                    if let Some(line) = &loaded.log {
                        log::warn!("{line}");
                    }
                    settings.layouts.list = loaded.list;
                    notices.extend(loaded.notices);
                }
                layouts::Reload::Unusable(notice) => notices.push(notice),
                layouts::Reload::Missing => {}
            }
            notices.truncate(MAX_NOTICES);
        }
        let (host_info, info_dropped) = inventory.info();
        notices.extend(host_info_app::dropped_notice(info_dropped));
        // The saved broadcast selections (their own file next to the config file).
        let (selections, selection_notices) = crate::modules::broadcast::saved::Store::open(
            crate::modules::broadcast::saved::default_path(),
        );
        notices.extend(selection_notices);
        // The broadcast history: in memory, from its file only if the setting asks for one.
        let (broadcast_history, history_notices) =
            crate::modules::broadcast::history::History::open(
                crate::modules::broadcast::history::default_path(),
                settings.broadcast.history_file,
                config_clean,
            );
        notices.extend(history_notices);
        // The input history: from its file only in the mode "file" (and not when the system
        // policy keeps it off the disk).
        let (editor_history, editor_notices) =
            editor_app::open_history(&settings.editor, config_clean);
        notices.extend(editor_notices);
        notices.truncate(MAX_NOTICES);
        apply_language(settings.general.language);
        theme::dim::set_ui_scale(settings.appearance.ui_scale);
        accent::apply(&settings.appearance.accent);
        let metrics = measure_cell(settings.appearance.font_size);
        let (tx, rx) = mpsc::unbounded();
        // The AI assistant's settings (`ai.toml`) and request log; tests have neither.
        let ai = modules::ai::Ai::open(
            config_path.as_deref(),
            logging::state_dir().as_deref(),
            &mut notices,
        );
        notices.truncate(MAX_NOTICES);
        let mut app = Self {
            w: Win::new(WinKey(1)),
            parked: Vec::new(),
            current: WinKey(1),
            next_win: 2,
            serial: 0,
            settings_window: None,
            pending_tear: None,
            last_monitor: None,
            last_scale: 1.0,
            boot_window: None,
            next_id: 1,
            next_tab_id: 1,
            tx,
            shell,
            metrics,
            update: UpdateState::Idle,
            update_dismissed: None,
            update_installed: None,
            update_check: update_check::ManualCheck::Idle,
            system_scheme: None,
            // Tests must never write into the real documents folder: they set their own.
            recording_env: if cfg!(test) {
                recorder::Env::default()
            } else {
                recorder::Env::from_process()
            },
            recording_sweep: recorder::SweepPlan::default(),
            closed: reopen::History::default(),
            // Tests never look at the real $EDITOR, PATH or runtime folder: they set their own.
            view_env: if cfg!(test) {
                scrollback_io::ViewEnv::default()
            } else {
                scrollback_io::ViewEnv::at_start()
            },
            view_swept: false,
            logo: titlebar::Logo::new(),
            meter: None,
            plugins: plugin_app::Plugins::none(),
            previews: HashMap::new(),
            modifiers: Modifiers::empty(),
            state_file,
            last_saved: None,
            session_error: None,
            keymap,
            modules,
            bars,
            command_tasks: Vec::new(),
            config_file: WatchedFile::new(config_path),
            snippets_file: WatchedFile::new(snippets_path),
            rules_file: WatchedFile::new(rules_path),
            rules: rules_app::RulesState::new(&settings.rules),
            tunnels_file: WatchedFile::new(tunnels_path),
            workspaces_file: WatchedFile::new(workspaces_path),
            workspace: None,
            themes_dir: WatchedFile::new(themes_dir),
            layouts_file: WatchedFile::new(layouts_path),
            snippet_values: HashMap::new(),
            settings,
            notices,
            loghl: Default::default(),
            ioc_marks: Default::default(),
            config_notices: Vec::new(),
            crash_hint: logging::state_dir().and_then(|dir| crashlog::pending(&dir)),
            recovery: recovery_app::State::default(),
            frame_pace: frame_pace::Pacer::default(),
            fx: terminal_settings::Effects::default(),
            settings_dialog: None,
            applied_scheme: None,
            scheme_asked: None,
            scheme_in_flight: false,
            scheme_request: false,
            booted: false,
            serving,
            focus_reported: None,
            applied_keys: None,
            next_group_id: 1,
            next_ring: 1,
            pick_click: None,
            selections,
            ring_patterns: HashMap::new(),
            broadcast_history,
            editor_history,
            compare: compare_app::Compare::default(),
            output_mark: None,
            watches: watch_app::Watches::new(),
            git_look: true,
            passwords: modules::filler::app::Passwords::default(),
            link_opener: links::open,
            palette_mru: palette::Mru::default(),
            present: present_app::State::default(),
            clips: Default::default(),
            anim_env_off: anim::env_disabled(std::env::var("PATINA_NO_ANIMATIONS").ok().as_deref()),
            system_animations: None,
            system_checked: None,
            // Tests never start the real program: they get a recorder.
            #[cfg(not(test))]
            notifier: Arc::new(notify::SystemRunner),
            #[cfg(test)]
            notifier: Arc::new(notify::tests::Recorder::default()),
            notify_rate: notify::RateState::default(),
            done_batch: None,
            #[cfg(test)]
            launch_program: None,
            failures: failures::Failures::default(),
            case: None,
            host_notes: Arc::new(notes_app::read()),
            host_info: Arc::new(host_info),
            inventory,
            transfer: transfer_app::State::new(),
            tunnels: tunnel_app::Tunnels::default(),
            // Tests never reach the real runtime folder: they set a socket of their own.
            persist: persist_app::State::at(persist_app::socket_at_start()),
            mux: sshmux_app::State::new(),
            checks: modules::checks::app::State::default(),
            tmux: tmux_app::Tmux::default(),
            ai,
            semsearch: semsearch_app::Shared::open(logging::state_dir().as_deref()),
            vpn,
            share,
            remote_devices,
            remote_paths,
            remote_shells: remote::shells_app::State::default(),
            library: library_app::State::at_start(),
            secrets: modules::secrets::vault::Secrets::new(modules::secrets::vault::default_path()),
            secret_access: modules::secrets::access::app::State::default(),
            secret_sources: modules::secrets::sources::Sources::default(),
        };
        // Scheme and shortcuts from the settings (language and font size are applied above).
        app.apply_settings();
        let size = grid_size(scaled_size(INITIAL_SIZE), app.metrics);
        // Shells kept in the session service come back first, in their windows and tabs: then
        // neither the start layout nor the session file opens (they would open them twice).
        let kept_windows = app.persist_reattach(size);
        let reattached = kept_windows.is_some();
        // Only the window that owns the session uses the start layout (a second one starts fresh).
        let start = layouts::start(
            app.settings.general.on_start,
            &app.settings.layouts,
            app.state_file.is_some() && !reattached,
            restore && !reattached,
        );
        let (start_layout, restore, start_notice) =
            (start.layout.cloned(), start.session, start.notice);
        if let Some(notice) = start_notice {
            log::info!("start: the start layout is missing; starting without it");
            app.add_notice(notice);
        }
        let mut start_windows = Task::none();
        if let Some(layout) = &start_layout {
            let snapshot = layout.to_snapshot();
            let restored = app.restore_tabs(&snapshot, size);
            app.mark_layout_tabs(0, layout.id);
            log::info!("start layout opened: {} tab(s)", restored.len());
            start_windows = app.restore_windows(0, &restored, &snapshot);
        }
        let snapshot = restore
            .then(|| app.state_file.as_deref().and_then(session_state::load))
            .flatten();
        let mut windows = Task::none();
        if let Some(snapshot) = &snapshot {
            let first = app.w.tabs.len();
            let restored = app.restore_tabs(snapshot, size);
            // A cut restore must not cost the panes that did not fit (see `recovery_app.rs`).
            if let Some(file) = app.state_file.clone() {
                app.keep_cut_session(first, snapshot, &file);
            }
            // The tabs of the other windows go to windows of their own.
            windows = app.restore_windows(first, &restored, snapshot);
            app.boot_window = windows::boot_window(snapshot);
            app.last_saved = Some(snapshot.clone());
            log::info!(
                "session restored: {} of {} tab(s) opened",
                restored.len(),
                snapshot.tabs.len()
            );
        } else if restore && app.state_file.is_some() {
            log::info!("session: nothing to restore (no usable session file)");
        }
        // The start layout and the session may both have pinned tabs.
        app.pinned_first();
        if app.w.tabs.is_empty() {
            // The window cannot open without this pane: when the restore filled the pane
            // limit (a session whose only window was the hidden dropdown), it gets one slot
            // of grace, as a pane started in place of another (the descriptor reserve
            // covers it). Otherwise every start would end here.
            app.recovery.replacing = Some(true);
            let pane = app.spawn_pane(size, None);
            app.recovery.replacing = None;
            let Some(pane) = pane else {
                eprintln!("Could not start shell");
                std::process::exit(1);
            };
            let panes = pages::Panes::new(pane.id, pane);
            // The restored tabs of other windows (a lone dropdown) already hold ids.
            let tab = app.new_tab_of(panes);
            app.w.tabs.push(tab);
        }
        app.bars_refresh();
        // Nothing animates at startup; later changes are compared with this state.
        app.w.anim_seen.active = app.tab().id;
        app.w.anims.set_enabled(app.animations_wanted());
        ui::set_reduce_motion(!app.animations_wanted());
        // Tests have no state folder (they open the card themselves).
        app.check_whats_new(
            logging::state_dir().as_deref(),
            used_before,
            env!("CARGO_PKG_VERSION"),
        );
        // Programs are told about focus changes from now on, not about the start.
        app.focus_reported = app.focus_holder();
        app.booted = true;
        let kept_windows = kept_windows.unwrap_or_else(Task::none);
        (app, rx, Task::batch([kept_windows, start_windows, windows]))
    }

    /// Rebuilds the remembered tabs, split layouts and panes. A plain pane gets a
    /// shell in its saved directory (a directory that is gone leads to the home
    /// directory). A host pane comes back disconnected: an idle terminal without a
    /// process that shows its host and waits for "Connect"; nothing connects by
    /// itself. The tabs of a saved host group form one group again (with a fresh
    /// id); broadcast starts off everywhere. Tabs whose panes cannot start are skipped.
    ///
    /// Returns the index in the snapshot of every tab added, in order.
    fn restore_tabs(&mut self, snapshot: &session_state::Snapshot, size: GridSize) -> Vec<usize> {
        let mut restored = Vec::new();
        let home = envpath::home();
        let mut groups = std::collections::HashMap::new();
        for indices in session_state::groups(snapshot) {
            let Some(name) = indices
                .first()
                .and_then(|first| snapshot.tabs[*first].group.as_ref())
                .map(|g| g.name.clone())
            else {
                continue;
            };
            let tag = group::GroupTag {
                id: self.next_group_id,
                name,
            };
            self.next_group_id += 1;
            groups.extend(indices.into_iter().map(|index| (index, tag.clone())));
        }
        // The panes of a tab count against the pane limit while the tab is built.
        let unplaced = self.recovery.unplaced;
        for (index, saved) in snapshot.tabs.iter().enumerate() {
            // The panes of the tab in reading order: the id each had in the file and the pane
            // that was made for it (a shell that fails to start leaves its place).
            let mut made: HashMap<PaneId, Pane> = HashMap::new();
            for (origin, leaf) in saved.page.root.leaves().into_iter().enumerate() {
                self.persist.next = self.persist.held_at(index, origin);
                let pane = if leaf.kind.as_str() == pages::TERMINAL {
                    let snap = session_state::PaneSnap::of_leaf(leaf);
                    self.spawn_from_snap(size, snap, home.clone())
                } else {
                    self.foreign_pane(size, leaf.kind.clone(), leaf.state.clone())
                };
                let Some(pane) = pane else {
                    continue;
                };
                self.count_unplaced(&pane);
                made.insert(leaf.id.0, pane);
            }
            // Nothing starts until the tab is pushed (or dropped) below.
            self.recovery.unplaced = unplaced;
            let started: HashMap<PaneId, PaneId> =
                made.iter().map(|(old, pane)| (*old, pane.id)).collect();
            let Some(page) = session_state::restored_page(&saved.page, &started) else {
                continue;
            };
            let contents = made.into_values().map(|pane| (pane.id, pane)).collect();
            let Some(panes) = pages::Panes::from_valid_page(page, contents) else {
                continue;
            };
            if index == snapshot.active {
                self.w.active = self.w.tabs.len();
            }
            let mut tab = self.new_tab_of(panes);
            tab.title = saved.title.clone();
            tab.group = groups.get(&index).cloned();
            tab.set_options(saved.options.clone());
            self.w.tabs.push(tab);
            restored.push(index);
        }
        restored
    }

    /// A pane as the session kept it: a host pane comes back disconnected, a shell starts in its
    /// folder (`home` when that is gone) with its profile. `None` if it cannot start.
    fn spawn_from_snap(
        &mut self,
        size: GridSize,
        leaf: session_state::PaneSnap,
        home: Option<std::path::PathBuf>,
    ) -> Option<Pane> {
        // A shell the session service kept (only while its layout comes back at the start).
        if let Some(pane) = self.attach_next(size, &leaf) {
            return Some(pane);
        }
        // A plugin pane comes back and reads its tree again (see `plugin_app/panes.rs`); one with
        // a terminal of its own comes back as the shell below (the view is put on it at the end).
        let view = leaf.plugin_view.clone().filter(|view| view.is_valid());
        if let Some(view) = view.as_ref().filter(|view| !view.terminal) {
            return self.plugin_view_restored(size, view, leaf.name.clone());
        }
        let mut pane = match leaf.valid_launch() {
            Some(launch) => {
                let launch = connection::Launch {
                    host: launch.host().to_owned(),
                    user: launch.user().map(str::to_owned),
                    connect: launch.connect(),
                };
                self.spawn_disconnected(size, launch, leaf.name)?
            }
            None => {
                let cwd = session_state::resolve_cwd(leaf.cwd.as_deref(), home);
                // The coding agent that ran here: offered to resume, only in its folder.
                let resume = modules::agents::detect::resume_offer(
                    leaf.agent.as_deref(),
                    false,
                    leaf.cwd.as_deref(),
                    cwd.as_deref(),
                )
                .filter(|_| self.agents_on());
                // A profile that still exists starts as before; a missing one (or a
                // file without profiles) gives the default profile. Quietly: a hint
                // for every pane would be noise.
                let resume_in = cwd.clone().filter(|_| resume.is_some());
                let mut pane =
                    self.spawn_profile(size, cwd, leaf.profile.as_deref(), false, true)?;
                pane.name = leaf.name;
                pane.agent.resume = resume;
                pane.agent.resume_in = resume_in;
                pane
            }
        };
        pane.broadcast_excluded = leaf.excluded;
        if let Some(view) = view.filter(|_| pane.launch.is_none()) {
            pane.plugin_view = Some(Box::new(plugin_app::PaneOpen::new(
                &view.plugin,
                &view.panel,
                true,
            )));
        }
        Some(pane)
    }

    /// The current layout, ready to be written. A host pane keeps its connection
    /// (host, user, ssh/tsh only: never the command or credentials), its name and
    /// its broadcast exclusion; a group tab keeps its title and group.
    fn snapshot(&self) -> session_state::Snapshot {
        self.snapshot_of(|_| true)
    }

    /// Like `snapshot`, with only the windows `keep` says so.
    fn snapshot_of(&self, keep: impl Fn(&Win) -> bool) -> session_state::Snapshot {
        let wins: Vec<&Win> = self
            .window_keys()
            .into_iter()
            .filter_map(|key| self.win(key))
            .filter(|win| keep(win))
            .collect();
        let tabs = wins
            .iter()
            .flat_map(|win| &win.tabs)
            .map(Self::tab_snap)
            .collect();
        let windows: Vec<_> = wins.iter().map(|win| win.snap()).collect();
        let active = windows.first().map_or(0, |window| window.active);
        // tmux tabs are tmux's to keep (see `tmux_app.rs`).
        let keep: Vec<bool> = wins
            .iter()
            .flat_map(|win| &win.tabs)
            .map(Tab::kept)
            .collect();
        session_state::Snapshot::new(active, tabs)
            .with_windows(windows)
            .keep_tabs(&keep)
    }

    /// The tabs of the acting window only (a copy of a tab, "Save window as layout").
    fn window_snapshot(&self) -> session_state::Snapshot {
        let tabs = self.w.tabs.iter().map(Self::tab_snap).collect();
        // tmux tabs are tmux's to keep (see `tmux_app.rs`).
        let keep: Vec<bool> = self.w.tabs.iter().map(Tab::kept).collect();
        session_state::Snapshot::new(self.w.active, tabs).keep_tabs(&keep)
    }

    /// What the session keeps of `tab`.
    fn tab_snap(tab: &Tab) -> session_state::TabSnap {
        use session_state::{GroupSnap, PaneSnap, TabSnap};
        let leaf = |handle| match tab.panes.get(handle) {
            Some(pane) => pane.saved_leaf(|| Self::pane_snap(pane)),
            None => PaneSnap::default().leaf(handle),
        };
        // Tunnel consoles are never kept (a tab never holds only those).
        let console = |handle| tab.panes.get(handle).is_some_and(Pane::is_tunnel);
        let page = session_state::snapshot_page(tab.panes.page(), &console, &leaf)
            .or_else(|| session_state::snapshot_page(tab.panes.page(), &|_| false, &leaf))
            .unwrap_or_else(|| TabSnap::single(&PaneSnap::default()));
        let group = tab
            .group
            .as_ref()
            .map(|tag| GroupSnap::new(tag.id, &tag.name));
        TabSnap {
            title: tab.title.clone(),
            page,
            group,
            options: tab.options(),
        }
    }

    /// What the session keeps of `pane`.
    fn pane_snap(pane: &Pane) -> session_state::PaneSnap {
        let launch = pane.launch.as_ref().and_then(|launch| {
            session_state::LaunchSnap::new(&launch.host, launch.user.as_deref(), launch.connect)
        });
        session_state::PaneSnap {
            // The directory of a host pane is that of ssh/tsh; it comes back without one.
            cwd: if launch.is_some() {
                None
            } else {
                pane.session
                    .working_directory()
                    .and_then(|p| p.to_str().map(str::to_owned))
            },
            // A pane started with another program (no host launch) comes back as a
            // plain shell: the program's name would mislead.
            name: if pane.launched && launch.is_none() {
                None
            } else {
                pane.name.clone()
            },
            // The coding agent of a local shell (offered to resume when it comes back).
            agent: pane
                .agent
                .program()
                .filter(|_| launch.is_none() && !pane.launched)
                .map(str::to_owned),
            launch,
            excluded: pane.broadcast_excluded,
            profile: pane.profile.clone(),
            plugin_view: pane
                .plugin_view
                .as_deref()
                .map(|open| session_state::ViewSnap {
                    plugin: open.plugin.clone(),
                    panel: open.kind.clone(),
                    view: open.view,
                    terminal: open.terminal,
                }),
        }
    }

    /// The tabs of all windows, window by window in the order they were opened.
    fn ordered_tabs(&self) -> impl Iterator<Item = &Tab> {
        self.window_keys()
            .into_iter()
            .filter_map(|key| self.win(key))
            .flat_map(|win| &win.tabs)
    }

    /// Writes the remembered layout if it changed since the last write.
    fn save_session(&mut self) {
        // The session service keeps the layout of its shells for the next start.
        self.persist_push_layout();
        let Some(file) = self.state_file.clone() else {
            return;
        };
        // session.json, or recovery.json while restore is off (see `recovery_app.rs`).
        let Some(file) = self.session_target(file) else {
            return;
        };
        let mut snapshot = self.snapshot();
        // "Both": the tabs of the start layout come from the layout at the next start; "Layout":
        // they come from it anyway, and a restore after a crash must not open them twice. Only
        // while that layout is still the start layout: else they would be lost.
        let start = matches!(
            self.settings.general.on_start,
            config::OnStart::Both | config::OnStart::Layout
        )
        .then(|| self.settings.layouts.start_layout().map(|layout| layout.id))
        .flatten();
        if let Some(start) = start {
            // The snapshot has no tmux tabs.
            let keep: Vec<bool> = self
                .ordered_tabs()
                .filter(|tab| tab.kept())
                .map(|tab| !tab.layouts.contains(&start))
                .collect();
            snapshot = snapshot.keep_tabs(&keep);
        }
        if self.last_saved.as_ref() == Some(&snapshot) {
            return;
        }
        match session_state::save(&file, &snapshot) {
            Ok(()) => {
                self.last_saved = Some(snapshot);
                self.session_error = None;
            }
            // Not marked as saved, so later ticks and `quit` try again; the same error is logged once.
            Err(err) => {
                let text = err.to_string();
                if self.session_error.as_ref() != Some(&text) {
                    eprintln!("Could not save session: {text}");
                    log::warn!("could not save the session: {}", err.kind());
                    self.session_error = Some(text);
                }
            }
        }
    }

    /// Saves the layout and ends the app.
    fn quit(&mut self) -> Task<Message> {
        // Text edits of the settings dialog that wait for their pause are applied and saved.
        let _ = self.close_settings_now();
        // The current state wins on a clean exit, also over a restore offer nobody answered.
        self.recovery.offer = None;
        self.save_session();
        // Held shells keep running ("Keep running") or end with Patina.
        self.persist_release_all();
        self.stop_all_recordings();
        self.stop_all_tunnels();
        self.tmux_kill_all();
        // The panes are not dropped at the end: their temporary files are deleted now.
        self.view_env.pending.delete_all();
        // What plugins stored and is not yet written.
        plugin::store::flush_all();
        iced::exit()
    }

    /// Rebuilds the keymap from the config overrides (`settings.keys`); returns notices
    /// for entries that had to fall back to the default.
    fn rebuild_keymap(
        &mut self,
        overrides: &std::collections::BTreeMap<String, String>,
    ) -> Vec<String> {
        let mut base = Keymap::default();
        let _ = self.modules.apply(&mut base);
        let (keymap, notices) = Keymap::from_overrides_on(base, overrides);
        self.keymap = keymap;
        self.sync_plugin_keys();
        notices
    }

    /// The visible tab.
    fn tab(&self) -> &Tab {
        self.w.tab()
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.w.tabs[self.w.active]
    }

    /// A pane in any tab (including hidden ones).
    fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        let (index, handle) = self.locate(id)?;
        self.w.tabs[index].panes.get_mut(handle)
    }

    /// Tab index and pane in any tab (including hidden ones).
    fn locate(&self, id: PaneId) -> Option<(usize, PaneId)> {
        self.w.locate(id)
    }

    fn tab_index(&self, id: TabId) -> Option<usize> {
        self.w.tab_index(id)
    }

    fn focused(&self) -> &Pane {
        self.w.focused()
    }

    fn focused_mut(&mut self) -> &mut Pane {
        let tab = self.tab_mut();
        tab.panes.get_mut(tab.focus()).expect("focused pane exists")
    }

    /// Sets the focus in the visible tab; the cursor rendering of both panes is redrawn.
    fn set_focus(&mut self, handle: PaneId) {
        let tab = self.tab_mut();
        if handle == tab.focus() {
            return;
        }
        // The terminal it leaves for a plugin view, or the one it comes to.
        let terminal = [handle, tab.focus()].into_iter().find_map(|h| {
            tab.panes
                .get(h)
                .filter(|pane| !pane.is_content_only())
                .map(|pane| pane.id)
        });
        if terminal.is_some() {
            self.w.terminal_focus = terminal;
        }
        let tab = self.tab_mut();
        for h in [tab.focus(), handle] {
            if let Some(pane) = tab.panes.get(h) {
                pane.cache.clear();
            }
        }
        // Focusing another pane than the maximised one brings the others back.
        if tab.panes.set_focus(handle) {
            tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
        }
        // Its input editor looks at the prompt again (it may have come while it was not looked at).
        if let Some(id) = tab.panes.get(handle).map(|pane| pane.id) {
            let _ = self.editor_refresh(id, false);
        }
    }

    /// The pane whose program has the keyboard focus: the focused pane of the shown tab of the
    /// window that has the keyboard focus.
    fn focus_holder(&self) -> Option<PaneId> {
        // The window system focuses one window at a time; should two say so (no event yet),
        // the current one wins.
        let win = self
            .windows()
            .filter(|win| win.focused)
            .max_by_key(|win| (win.key == self.current, win.serial))?;
        let tab = win.tabs.get(win.active)?;
        tab.panes.get(tab.focus()).map(|pane| pane.id)
    }

    /// Tells programs that asked for focus reports (mode 1004) that their pane lost or gained
    /// the focus. Run after every message, so every way the focus moves is covered (a click, a
    /// tab switch, a closed pane or tab, the window's focus): the pane that had it is told it
    /// lost it, the one that has it now that it gained it. Only these panes get it, never a
    /// broadcast.
    fn sync_focus_reports(&mut self) {
        let holder = self.focus_holder();
        if holder == self.focus_reported {
            return;
        }
        for (id, focused) in [(self.focus_reported, false), (holder, true)] {
            let Some(pane) = id.and_then(|id| self.any_pane(id)) else {
                continue;
            };
            if !pane.status.is_running() {
                continue;
            }
            if let Some(bytes) = mouse_report::focus_report(pane.session.mode(), focused) {
                pane.session.write(bytes);
            }
        }
        self.focus_reported = holder;
    }

    /// Starts a new session with a fresh pane ID, with the default profile.
    fn spawn_pane(&mut self, size: GridSize, cwd: Option<std::path::PathBuf>) -> Option<Pane> {
        self.spawn_profile(size, cwd, None, false, false)
    }

    /// Starts a pane with a profile: `wanted` names it (`None`, or a name that does not exist
    /// any more: the default profile). `cwd` is where the pane starts without a profile (that of
    /// the pane it comes from); `new_tab` lets the profile's own start directory replace it.
    /// `quiet` (a restored session) logs what had to be replaced instead of showing a notice.
    /// Whatever in the profile cannot be used is replaced by what a plain pane does.
    fn spawn_profile(
        &mut self,
        size: GridSize,
        cwd: Option<std::path::PathBuf>,
        wanted: Option<&str>,
        new_tab: bool,
        quiet: bool,
    ) -> Option<Pane> {
        let known = wanted.filter(|name| {
            *name == profiles::BUILTIN_NAME || self.settings.profiles.get(name).is_some()
        });
        if wanted.is_some() && known.is_none() {
            log::info!("a pane's profile no longer exists; the default profile is used");
        }
        let profile = match known {
            Some(name) => self.settings.profiles.get(name).cloned(),
            None => self.settings.profiles.default_profile().cloned(),
        };
        let label = profile
            .as_ref()
            .map_or(profiles::BUILTIN_NAME, |profile| profile.name.as_str())
            .to_owned();
        let login_shell = shellint::login_shell();
        let plan = profiles::plan_spawn(
            &profiles::SpawnRequest {
                profile: profile.as_ref(),
                inherited_cwd: cwd,
                use_profile_cwd: new_tab,
                // Tests start fixed shells and leave the shell integration off.
                integration: self.settings.shell.integration && !cfg!(test),
                login_shell: login_shell.as_deref(),
            },
            &profiles::System,
        );
        for problem in &plan.problems {
            // Only the kind of problem and the profile's name; never a value.
            log::warn!("profile \"{label}\": {}", problem.kind());
            if !quiet {
                self.add_notice(problem.notice(&label));
            }
        }
        let (program, mut env) = match plan.program {
            Some((program, args)) => match plan
                .integration
                .and_then(|kind| shellint::prepare_kind(kind, &program))
            {
                Some(setup) => (Some(Shell::new(setup.program, setup.args)), setup.env),
                None => (Some(Shell::new(program, args)), Vec::new()),
            },
            None => match self.shell_integration(self.shell.is_none()) {
                Some(setup) => (Some(Shell::new(setup.program, setup.args)), setup.env),
                None => (self.shell.clone(), Vec::new()),
            },
        };
        // The profile's variables come last, on top of the usual ones (the denied ones are gone),
        // then those of the active workspace.
        env.extend(plan.env);
        env.extend(self.workspace_env());
        let mut pane = self.start_pane(size, plan.cwd, program, env)?;
        pane.profile = Some(label);
        Some(pane)
    }

    /// Like `spawn_pane`, with the program to start (`None`: `$SHELL`). The program
    /// is executed directly, never through a shell.
    fn spawn_pane_with(
        &mut self,
        size: GridSize,
        cwd: Option<std::path::PathBuf>,
        program: Option<Shell>,
    ) -> Option<Pane> {
        // A plain local shell may get the shell integration; anything else starts as asked.
        let (program, env) = match self.shell_integration(program.is_none()) {
            Some(plan) => (Some(Shell::new(plan.program, plan.args)), plan.env),
            None => (program, Vec::new()),
        };
        self.start_pane(size, cwd, program, env)
    }

    fn start_pane(
        &mut self,
        size: GridSize,
        cwd: Option<std::path::PathBuf>,
        program: Option<Shell>,
        env: Vec<(String, String)>,
    ) -> Option<Pane> {
        if self.pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        // A VPN shell always runs here: its tunnel lives in this process.
        let (program, vpn) = vpn_app::wrap(&self.vpn, program);
        match self.start_session(id, program, cwd, size, &env, !vpn) {
            Ok(session) => {
                self.next_id += 1;
                let mut pane = Pane::new(id, session);
                pane.editor = editor_app::PaneEditor::for_new_pane(self.settings.editor.enabled);
                Some(pane)
            }
            Err(err) => {
                eprintln!("Could not start new shell: {err}");
                self.shell_start_failed(&err);
                None
            }
        }
    }

    /// Starts the session of pane `id`. With persistent sessions (and `held`) it runs in the
    /// session service; a local one if not, or when the service fails.
    fn start_session(
        &mut self,
        id: PaneId,
        program: Option<Shell>,
        cwd: Option<std::path::PathBuf>,
        size: GridSize,
        env: &[(String, String)],
        held: bool,
    ) -> std::io::Result<Session> {
        let (cell, tx, options) = (
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let link = if held { self.persist_link() } else { None };
        let session = link.and_then(|link| {
            Session::start_held(
                id,
                program.clone(),
                cwd.clone(),
                size,
                cell,
                tx.clone(),
                options.clone(),
                env,
                &link,
            )
            .map_err(|err| self.persist_start_failed(&err))
            .ok()
        });
        match session {
            Some(session) => Ok(session),
            None => Session::start(id, program, cwd, size, cell, tx, options, env),
        }
    }

    /// How to start the user's shell with the shell integration, if the setting is on and
    /// the pane is a plain local shell (`plain`) of a supported kind. Never for panes of
    /// hosts or other programs. Tests start fixed shells and leave this off.
    fn shell_integration(&self, plain: bool) -> Option<shellint::Plan> {
        if cfg!(test) || !shellint::wanted(self.settings.shell.integration, plain) {
            return None;
        }
        let shell = shellint::login_shell();
        let plan = shellint::prepare(shell.as_deref());
        // Only the program name of the shell, never its path or arguments.
        let name = shell
            .as_deref()
            .and_then(|s| std::path::Path::new(s).file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("unknown");
        match &plan {
            Some(_) => log::debug!("shell integration enabled for a new pane (shell: {name})"),
            None => log::info!("shell integration skipped (shell: {name}): unsupported shell or the files could not be set up"),
        }
        plan
    }

    /// Splits the focused pane; the new shell starts in the same directory.
    fn split_focused(&mut self, axis: Axis) {
        // In a tmux tab tmux splits its pane.
        if self.tmux_split(axis) {
            return;
        }
        if self.tab().panes.too_deep_to_split(self.tab().focus()) {
            self.show_toast(split_too_deep());
            return;
        }
        let focused = self.focused();
        let size = half_grid(&focused.session, axis);
        let cwd = focused.session.working_directory();
        // The new shell starts like the one it is split from: same profile, same directory.
        let profile = focused.profile.clone();
        let Some(pane) = self.spawn_profile(size, cwd, profile.as_deref(), false, false) else {
            return;
        };
        self.split_in(axis, pane);
    }

    /// Puts `pane` beside the focused pane and focuses it. It joins the broadcast of the tab or
    /// group the focused pane takes part in (never a ring of picked panes).
    fn split_in(&mut self, axis: Axis, pane: Pane) {
        // tmux arranges a tmux tab: another pane gets a tab of its own.
        let Some(pane) = self.tmux_keep_out(pane) else {
            return;
        };
        let (id, ring) = (pane.id, self.focused().ring.filter(|ring| ring.whole));
        let tab = self.tab_mut();
        let focus = tab.focus();
        if tab.panes.split(axis, focus, id, pane).is_ok() {
            self.set_focus(id);
            if ring.is_some() {
                self.set_ring(&[id], ring);
            }
        } else {
            self.show_toast(split_too_deep());
        }
    }

    /// Closes a pane in the visible tab; closing the last pane closes the tab.
    fn close_pane(&mut self, handle: PaneId) -> Task<Message> {
        self.close_pane_at(self.w.active, handle)
    }

    /// Closes a pane in any tab. Closing the last pane closes the tab,
    /// closing the last tab closes the window.
    /// With "Ask before closing running programs" a program other than the shell asks first.
    fn close_pane_at(&mut self, index: usize, handle: PaneId) -> Task<Message> {
        // The console of a running tunnel hides instead (the tunnel runs on).
        if self.tunnel_before_close(index, handle) {
            return Task::none();
        }
        // A pane of a running tmux connection detaches it instead (the session keeps running).
        if self.tmux_intercept_close_pane(index, handle) {
            return Task::none();
        }
        let tab = &self.w.tabs[index];
        if tab.panes.len() <= 1 {
            let id = tab.id;
            return self.close_tabs_checked(vec![id]);
        }
        if self.settings.extras.confirm_close_running {
            if let Some((id, program)) = tab
                .panes
                .get(handle)
                .and_then(|pane| Some((pane.id, pane.session.foreground_job()?)))
            {
                let mut pending = tabmenu::PendingClose::new(
                    Vec::new(),
                    tabmenu::CloseWhy::Running(tabmenu::RunScope::Pane(program)),
                );
                pending.pane = Some(id);
                return self.ask_close(pending);
            }
        }
        self.close_pane_now(index, handle)
    }

    /// Closes a pane without asking (its recording is finished first); the last pane of a tab
    /// closes the tab.
    fn close_pane_now(&mut self, index: usize, handle: PaneId) -> Task<Message> {
        if self.tunnel_before_close(index, handle) {
            return Task::none();
        }
        let tab = &self.w.tabs[index];
        if tab.panes.len() <= 1 {
            let id = tab.id;
            return self.close_tabs_now(&[id]);
        }
        // Only now: a question before (protected tab, running program) may keep the pane.
        if let Some(id) = tab
            .panes
            .get(handle)
            .filter(|pane| pane.session.is_recording())
            .map(|pane| pane.id)
        {
            let _ = self.stop_recording(id);
        }
        self.remember_pane(index, handle);
        if let Some(id) = self.w.tabs[index].panes.get(handle).map(|pane| pane.id) {
            self.rules.runtime.pane_closed(id);
        }
        let tab = &mut self.w.tabs[index];
        let had_focus = handle == tab.focus();
        let was_maximised = tab.panes.maximized().is_some();
        if let Some((_closed, sibling)) = tab.panes.close(handle) {
            if had_focus {
                if let Some(pane) = tab.panes.get(sibling) {
                    pane.cache.clear();
                }
            }
            // Closing the maximised pane restores the layout by itself; a single pane left
            // is not "maximised" any more.
            if was_maximised && tab.panes.maximized().is_none() {
                tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
            }
        }
        // Its tab may have lost its last broadcasting pane (and with it its input line).
        self.prune_input_lines();
        self.tmux_prune_links();
        Task::none()
    }

    /// Shows only the focused pane of the visible tab, or brings the other panes back.
    /// The sessions of hidden panes keep running; nothing is resized for them (they are
    /// not laid out while hidden, so their terminals keep their last size).
    fn toggle_maximise(&mut self) {
        self.w.pane_drag = None;
        if self.tmux_guard() {
            return;
        }
        let metrics = self.metrics;
        let tab = self.tab_mut();
        let focus = tab.focus();
        let before = tab.panes.maximized();
        if panelayout::toggle_maximise(&mut tab.panes, focus) == panelayout::Maximise::Unchanged {
            return;
        }
        let after = tab.panes.maximized();
        // The "maximised" pill adds or removes the header row of unnamed panes.
        for handle in [before, after].into_iter().flatten() {
            if let Some(pane) = tab.panes.get_mut(handle) {
                let had_strip = pane.has_strip(before == Some(handle));
                pane.strip_changed(had_strip, after == Some(handle), metrics);
            }
        }
        tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
    }

    /// The button went down on the name of pane `id`: the pane gets the focus; a drag
    /// starts once the pointer moves (see `panedrag.rs`). Nothing while maximised.
    fn press_pane_name(&mut self, id: PaneId) {
        let Some((index, handle)) = self.locate(id) else {
            return;
        };
        if index != self.w.active
            || self.tab().panes.maximized().is_some()
            || self.tab().panes.len() < 2
        {
            return;
        }
        self.set_focus(handle);
        self.w.input_line_focused = false;
        // tmux arranges a tmux tab: its panes cannot be dragged.
        if self.tab().tmux.is_some() {
            return;
        }
        self.w.pane_drag = Some(panedrag::Drag::press(self.tab().id, id));
    }

    /// The button was released after a press on a pane name: a click only focuses (done at
    /// the press); a drag over a zone moves or swaps the panes.
    fn release_pane_name(&mut self) {
        let Some(drag) = self.w.pane_drag.take() else {
            return;
        };
        let panedrag::Outcome::Drop { pane, onto, zone } = drag.release() else {
            return;
        };
        let Some(index) = self.tab_index(drag.tab) else {
            return;
        };
        let (Some((from_tab, from)), Some((to_tab, to))) = (self.locate(pane), self.locate(onto))
        else {
            return;
        };
        // Within one tab only.
        if from_tab != index || to_tab != index {
            return;
        }
        let tab = &mut self.w.tabs[index];
        if panelayout::drop_pane(&mut tab.panes, from, to, zone) {
            tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
        }
    }

    /// Drops a drag whose pane or tab is gone, or that cannot go on any more
    /// (another tab was selected, the pane was maximised).
    fn check_pane_drag(&mut self) {
        let Some(drag) = self.w.pane_drag else {
            return;
        };
        let valid = self.tab_index(drag.tab) == Some(self.w.active)
            && self.tab().panes.maximized().is_none()
            && self
                .locate(drag.pane)
                .is_some_and(|(index, _)| index == self.w.active);
        if !valid {
            self.w.pane_drag = None;
        }
    }

    /// Opens a tab with the default profile, in the working directory of the active pane
    /// (unless the profile has a start directory of its own).
    fn new_tab(&mut self) {
        self.new_tab_with(None);
    }

    /// Opens a tab with the profile `wanted` (`None`: the default profile).
    fn new_tab_with(&mut self, wanted: Option<&str>) {
        let focused = self.focused();
        let size = grid_size_of(&focused.session);
        let cwd = focused.session.working_directory();
        let Some(pane) = self.spawn_profile(size, cwd, wanted, true, false) else {
            return;
        };
        let panes = pages::Panes::new(pane.id, pane);
        let tab = self.new_tab_of(panes);
        self.w.tabs.push(tab);
        self.select_tab(self.w.tabs.len() - 1);
    }

    /// A tab of `panes` with a fresh id (not part of any window yet).
    fn new_tab_of(&mut self, panes: pages::Panes<Pane>) -> Tab {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        Tab::new(id, panes)
    }

    fn select_tab(&mut self, index: usize) {
        if index >= self.w.tabs.len() {
            return;
        }
        self.w.active = index;
        self.w.tabs[index].finished = None;
        self.w.tabs[index].bell = false;
        // The input line of the tab shown before loses the keyboard focus, and so does a dock:
        // the keys go to the tab that was switched to.
        self.w.input_line_focused = false;
        self.w.sidebar.focused = false;
        // The tab's drawing areas are rebuilt.
        for (_, pane) in self.w.tabs[index].panes.iter() {
            pane.cache.clear();
        }
    }

    /// Switches cyclically by `delta` tabs.
    fn step_tab(&mut self, delta: isize) {
        let count = self.w.tabs.len() as isize;
        self.select_tab((self.w.active as isize + delta).rem_euclid(count) as usize);
    }

    /// Moves the tab from `from` to `to`; the active tab stays the same.
    fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.w.tabs.len() || to >= self.w.tabs.len() {
            return;
        }
        let active_id = self.tab().id;
        let tab = self.w.tabs.remove(from);
        self.w.tabs.insert(to, tab);
        self.w.active = self.tab_index(active_id).unwrap_or(0);
    }

    /// Moves the active tab by `delta` positions (no wrap-around at the edges).
    fn move_active_tab(&mut self, delta: isize) {
        let pinned = self.pinned_count();
        if let Some(target) =
            tabdrag::keyboard_target(self.w.active, delta, self.w.tabs.len(), pinned)
        {
            self.move_tab(self.w.active, target);
        }
    }

    /// The number of pinned tabs (they come first).
    fn pinned_count(&self) -> usize {
        self.w.pinned_count()
    }

    /// The geometry of the tab strip now.
    fn strip(&self) -> titlebar::StripLayout {
        self.w.strip()
    }

    /// A tab drag ends when the tabs changed under it (one was opened, closed, pinned or moved
    /// by a shortcut meanwhile).
    fn check_tab_drag(&mut self) {
        if let Some(drag) = self.w.tab_drag {
            let still = drag.count == self.w.tabs.len()
                && drag.pinned_tabs == self.pinned_count()
                && self
                    .w
                    .tabs
                    .get(drag.from)
                    .is_some_and(|tab| tab.id == drag.tab);
            if !still {
                self.w.tab_drag = None;
            }
        }
    }

    /// The button was let go over the tab strip or anywhere else: the dragged tab lands.
    fn end_tab_drag(&mut self) {
        let layout = self.strip();
        if let Some(drag) = self.w.tab_drag.take() {
            match drag.release(&layout) {
                tabdrag::Outcome::Move { from, to } => self.move_tab(from, to),
                // Where it lands shows soon (see `App::tear_landed`).
                tabdrag::Outcome::TearOff => {
                    self.pending_tear = Some(windows::Tear {
                        tab: drag.tab,
                        from: self.w.key,
                    });
                }
                tabdrag::Outcome::Click | tabdrag::Outcome::Nothing => {}
            }
        }
    }

    /// Escape drops a pane moved by its name or a dragged tab (nothing changes); then it
    /// is used up. A tab that is only pressed is let go too (its release may have been
    /// missed), but the key goes on.
    fn escape_drags(&mut self) -> bool {
        let dragging =
            self.w.pane_drag.is_some() || self.w.tab_drag.is_some_and(|drag| drag.is_active());
        self.w.pane_drag = None;
        self.w.tab_drag = None;
        dragging
    }

    /// Closes a tab together with its shells; closing the last tab closes the window (the last
    /// window ends Patina without writing the session: the previous snapshot stays).
    fn close_tab(&mut self, index: usize) -> Task<Message> {
        // The last tab of the last window ends Patina: running SSH tunnels stop too (asked once).
        if self.w.tabs.len() <= 1 && self.parked.is_empty() {
            let tab = &self.w.tabs[index];
            let id = tab.id;
            // Its shell ended already (only consoles may be left): Cancel gives it a new one.
            // Only a local shell is replaced: an ended host pane keeps its output and its
            // Reconnect, a console its tunnel.
            let ended = tab
                .panes
                .iter()
                .all(|(_, pane)| pane.is_tunnel() || pane.session.exit().is_some())
                && tab.panes.iter().any(|(_, pane)| pane.is_local_shell());
            let ended = if ended { vec![id] } else { Vec::new() };
            if let Some(task) = self.tunnel_quit_guard(vec![id], ended) {
                return task;
            }
        }
        // Tunnels belong to the application: their consoles hide, the tunnels run on.
        self.park_consoles(index);
        self.remember_tab(index);
        for (_, pane) in self.w.tabs[index].panes.iter() {
            self.rules.runtime.pane_closed(pane.id);
        }
        self.stop_recordings_in_tab(index);
        if self.w.tabs.len() <= 1 {
            return self.drop_acting_window();
        }
        // Its shells end with it.
        drop(self.detach_tab(index));
        // Broadcasts it alone took part in are forgotten.
        self.prune_input_lines();
        self.tmux_prune_links();
        Task::none()
    }

    /// Takes the tab `index` out of the acting window (to close or move it); its name field and
    /// its menu go with it. The last tab leaves the window empty: the caller closes it.
    fn detach_tab(&mut self, index: usize) -> Tab {
        let closed = self.w.tabs.remove(index);
        if self.w.hovered_tab == Some(closed.id) {
            self.w.hovered_tab = None;
        }
        self.w.tab_drag = None;
        // Its name field and its menu go with it.
        if self
            .w
            .tab_rename
            .as_ref()
            .is_some_and(|(id, _)| *id == closed.id)
        {
            self.w.tab_rename = None;
        }
        if self.w.tab_menu.is_some_and(|menu| menu.tab == closed.id) {
            self.w.tab_menu = None;
        }
        if self.w.tabs.is_empty() {
            self.w.active = 0;
        } else if index < self.w.active {
            self.w.active -= 1;
        } else {
            self.w.active = self.w.active.min(self.w.tabs.len() - 1);
            self.select_tab(self.w.active);
        }
        closed
    }

    /// Title of a tab: the name or else the shell title of its active pane, otherwise `None`.
    fn tab_title(tab: &Tab, from_host: bool) -> Option<&str> {
        let pane = tab.panes.get(tab.focus())?;
        if from_host && pane.name.is_none() {
            if let Some(host) = pane.connected_host() {
                return Some(host);
            }
        }
        let title = pane.name.as_deref().unwrap_or(pane.title.as_str());
        (!title.is_empty()).then_some(title)
    }

    /// A command for the window of `self.w` (none in tests, which open no window).
    fn window_task(&self, task: impl FnOnce(iced::window::Id) -> Task<Message>) -> Task<Message> {
        self.w.window.map_or_else(Task::none, task)
    }

    fn update_title(&mut self, event: titlebar::Event) -> Task<Message> {
        use titlebar::Event as Bar;
        match event {
            Bar::SelectTab(id) => {
                // A press in the name field of a tab places the cursor; it does not drag.
                let renaming = self
                    .w
                    .tab_rename
                    .as_ref()
                    .is_some_and(|(tab, _)| *tab == id);
                if let Some(index) = self.tab_index(id).filter(|_| !renaming) {
                    self.select_tab(index);
                    self.w.tab_drag = Some(tabdrag::Drag::press(
                        id,
                        index,
                        self.w.tabs.len(),
                        self.pinned_count(),
                    ));
                }
            }
            // The tab itself saw the release (also when the press came in the same batch of
            // events, before the listener for the release was there).
            Bar::TabRelease => self.end_tab_drag(),
            Bar::CloseTab(id) => return self.close_tabs_checked(vec![id]),
            Bar::HoverTab(hovered) => self.w.hovered_tab = hovered,
            Bar::RenameTab(id) => return self.open_tab_rename(id),
            Bar::TabMenu(id) => self.open_tab_menu(id),
            Bar::RenameInput(value) => {
                if let Some((_, rename)) = &mut self.w.tab_rename {
                    // Control characters never enter the field; the length is bounded.
                    rename.value = value
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(panename::MAX_NAME_CHARS)
                        .collect();
                }
            }
            Bar::RenameCommit => self.finish_tab_rename(true),
            Bar::NewTab => self.new_tab(),
            Bar::NewTabMenu => self.open_profile_menu(),
            Bar::OpenSettings => self.open_settings(),
            Bar::ToggleBroadcast => return self.open_broadcast_menu(),
            Bar::TogglePresentation => return self.present_toggle(),
            Bar::PresentationMenu => return self.present_open_menu(),
            Bar::OpenSearch => return self.open_search(),
            Bar::BarPress => {
                let now = Instant::now();
                let double = self
                    .w
                    .last_bar_press
                    .is_some_and(|last| now.duration_since(last) < DOUBLE_CLICK_INTERVAL);
                self.w.last_bar_press = (!double).then_some(now);
                return self.window_task(move |id| {
                    if double {
                        iced::window::toggle_maximize(id)
                    } else {
                        iced::window::drag(id)
                    }
                });
            }
            // The dropdown window hides instead (a minimised one could not be toggled back).
            Bar::Minimize if self.w.dropdown && self.serving => return self.hide_dropdown(),
            Bar::Minimize => {
                self.w.minimised = true;
                return self.window_task(|id| iced::window::minimize(id, true));
            }
            Bar::OpenMeter => self.w.meter_card = !self.w.meter_card && self.meter.is_some(),
            Bar::AutomaticPause => return self.toggle_automatic_pause(),
            Bar::OpenTunnels => return self.open_tunnel_list(None),
            Bar::PluginItem { plugin, command } => {
                if let Some(command) = command {
                    return self.run_plugin_command(&plugin, &command);
                }
            }
            Bar::PluginUi { key, msg } => {
                return self.plugin_message(crate::plugin_app::Msg::Ui { key, msg });
            }
            Bar::ToggleMaximize => return self.window_task(iced::window::toggle_maximize),
            Bar::CloseWindow => return self.request_close_window(),
            Bar::Resize(direction) => {
                return self.window_task(move |id| iced::window::drag_resize(id, direction))
            }
            Bar::Wheel(delta) => {
                let layout = self.strip();
                self.w.tab_scroll = layout.clamp(self.w.tab_scroll + titlebar::wheel_delta(delta));
                return titlebar::scroll_strip(self.w.key.0, self.w.tab_scroll);
            }
            Bar::Scrolled(offset) => self.w.tab_scroll = offset,
        }
        Task::none()
    }

    /// Handles a message in the window it is for (see `App::route`).
    fn update(&mut self, message: Message) -> Task<Message> {
        #[cfg(debug_assertions)]
        debug_panic::on_update();
        let Some((target, message)) = self.route(message) else {
            return Task::none();
        };
        self.make_acting(target);
        focus::set_window(self.w.key.0);
        self.git_note(&message);
        let acting = self.w.key;
        self.sync_header_pills();
        // What the work started now answers belongs to this window, whichever is current then.
        let task = self
            .update_acting(message)
            .map(move |message| windows::for_window(acting, message));
        self.sync_header_pills();
        // Between messages the current window is the acting one.
        let current = self.current;
        self.make_acting(current);
        focus::set_window(self.w.key.0);
        // Programs learn about focus changes in any window.
        self.sync_focus_reports();
        self.sync_tunnel_page();
        let secrets = self.secrets_sync();
        self.present_sync();
        self.render_check();
        Task::batch([task, secrets, self.take_command_tasks()])
    }

    /// Handles a message for the acting window `self.w`; afterwards keeps its tab strip and
    /// search field in step with whatever tab became active.
    fn update_acting(&mut self, message: Message) -> Task<Message> {
        let before = self.tab_view_state();
        let shown_before = self.w.tabs.get(self.w.active).map(|tab| tab.id);
        let animations_before = self.settings.general.animations;
        let scale_before = theme::dim::ui_scale();
        let task = self.update_message(message);
        if self.w.tabs.get(self.w.active).map(|tab| tab.id) != shown_before {
            self.tab_shown();
        }
        self.check_pane_drag();
        self.check_tab_drag();
        self.commit_stale_renames();
        let task = Task::batch([
            task,
            self.sync_animations(animations_before),
            self.sync_window_limits(scale_before),
            self.ask_system_scheme_if_wanted(),
            self.rules_flush(),
            self.sharing_flush(),
            self.previews_due(),
        ]);
        let after = self.tab_view_state();
        if before == after {
            return task;
        }
        // The focus moves in every window (iced): a window in the background leaves it alone.
        let focus = if self.takes_text_focus() {
            self.focus_search()
        } else {
            Task::none()
        };
        Task::batch([task, self.scroll_active_tab_into_view(), focus])
    }

    /// Whether the acting window may move the keyboard focus between text fields: only the
    /// current one (a focus operation reaches the fields of every window).
    fn takes_text_focus(&self) -> bool {
        self.w.key == self.current
    }

    /// Takes the keyboard focus from the text fields, when the acting window may (see
    /// `takes_text_focus`): fields of a window in the background have no focus to give away.
    fn release_if_text_focused(&self) -> Task<Message> {
        if self.takes_text_focus() {
            focus::release_text()
        } else {
            Task::none()
        }
    }

    /// Before a card or question opens over the acting window: its menus, a tab drag, the tab
    /// rename (applied), the palette, the search in all panes and the host picker close.
    fn close_for_card(&mut self) {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.tab_menu = None;
        self.w.tab_drag = None;
        self.finish_tab_rename(true);
        self.w.palette = None;
        self.w.all_search = None;
        self.w.jobs = None;
        self.w.picker = None;
    }

    /// The smallest window size follows the interface scale (the header bar needs
    /// its width); a changed scale also asks the window to grow if it became too small.
    fn sync_window_limits(&self, scale_before: f32) -> Task<Message> {
        if theme::dim::ui_scale() == scale_before {
            return Task::none();
        }
        let min = scaled_size(MIN_SIZE);
        Task::batch(
            self.windows()
                .filter_map(|win| win.window)
                .map(|id| iced::window::set_min_size(id, Some(min))),
        )
    }

    /// What decides the tab strip position and the search focus: the active
    /// tab and its place, the tab count and the width available to the strip.
    fn tab_view_state(&self) -> (TabId, usize, usize, usize, u32, u32) {
        (
            self.tab().id,
            self.w.active,
            self.w.tabs.len(),
            self.pinned_count(),
            self.w.window_width.to_bits(),
            theme::dim::ui_scale().to_bits(),
        )
    }

    /// Scrolls the tab strip so that the active tab is fully visible.
    fn scroll_active_tab_into_view(&mut self) -> Task<Message> {
        let layout = self.strip();
        self.w.tab_scroll = layout.ensure_visible(self.w.tab_scroll, self.w.active);
        titlebar::scroll_strip(self.w.key.0, self.w.tab_scroll)
    }

    /// Puts the keyboard focus into the search field of the focused pane, if
    /// its search bar is open (the focus is lost when another tab was shown).
    fn focus_search(&self) -> Task<Message> {
        match self.search_focus_target() {
            Some(id) => iced::widget::operation::focus(id),
            None => Task::none(),
        }
    }

    fn search_focus_target(&self) -> Option<iced::widget::Id> {
        // The dialogs and cards have fields of their own (or none) and keep the focus:
        // the search bar behind them must not pull it away (a resized window, another zoom).
        if self.dialog_open() {
            return None;
        }
        // The host picker is modal: its search field keeps the focus.
        if let Some(picker) = &self.w.picker {
            return Some(picker.search_id.clone());
        }
        if let Some(pick) = &self.w.broadcast_pick {
            return Some(pick.filter_id.clone());
        }
        if let Some(palette) = &self.w.palette {
            return Some(palette.input_id.clone());
        }
        if let Some(card) = &self.w.all_search {
            return Some(card.input_id.clone());
        }
        self.focused()
            .search
            .as_ref()
            .map(|search| search.id.clone())
    }

    /// The messages of the update offer and its banner.
    fn update_banner_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::UpdateFound(available) => {
                // Only show if nothing else is going on, "Later" was not chosen
                // and the version is not installed already.
                let installed = self
                    .update_installed
                    .as_ref()
                    .is_some_and(|v| !updater::is_newer(&available.version, v));
                if self.update == UpdateState::Idle
                    && self.update_dismissed.as_ref() != Some(&available.version)
                    && !installed
                {
                    self.update = UpdateState::Available(available);
                    self.update_check_follow_banner();
                }
                return Task::none();
            }
            Message::UpdateAccept => {
                let UpdateState::Available(available) = self.update.clone() else {
                    return Task::none();
                };
                if !available.installable() {
                    return Task::none();
                }
                self.update = UpdateState::Installing(available.clone());
                self.update_check_follow_banner();
                return Task::perform(
                    async move {
                        let version = available.version.clone();
                        updater::blocking(move || updater::install(&available))
                            .await
                            .and_then(|result| result)
                            .map(|()| version)
                    },
                    Message::UpdateFinished,
                );
            }
            Message::UpdateDismiss => {
                // Installing cannot be cancelled; otherwise close the banner.
                match &self.update {
                    UpdateState::Installing(_) => {}
                    UpdateState::Available(available) => {
                        self.update_dismissed = Some(available.version.clone());
                        self.update = UpdateState::Idle;
                    }
                    _ => self.update = UpdateState::Idle,
                }
                self.update_check_follow_banner();
                return Task::none();
            }
            Message::UpdateFinished(result) => {
                self.update = match result {
                    Ok(version) => {
                        self.update_installed = Some(version.clone());
                        UpdateState::Installed(version)
                    }
                    Err(error) => UpdateState::Failed(error),
                };
                self.update_check_follow_banner();
                return Task::none();
            }
            Message::UpdateCheckDone(result) => {
                self.update_check_done(result);
                return Task::none();
            }
            // Only the update messages come here.
            _ => {}
        }
        Task::none()
    }

    /// An event of the terminal of pane `id` (in any tab, hidden ones too).
    fn term_message(&mut self, id: PaneId, event: TermEvent) -> Task<Message> {
        // The consoles of SSH tunnels: the hidden ones, and the end of every one.
        if let Some(task) = self.tunnel_term_event(id, &event) {
            return task;
        }
        // Events reach panes in all tabs, including hidden ones.
        let Some((index, handle)) = self.locate(id) else {
            return Task::none();
        };
        if let TermEvent::Exit(code) = event {
            return self.pane_exited(index, handle, code);
        }
        if let TermEvent::Bell = event {
            self.ring_bell(index, handle);
            return Task::none();
        }
        // A recording that ended by itself (disk full): finish it and say so. The wake-up
        // counts as handled first, so a failure that comes later asks again.
        if matches!(event, TermEvent::Wakeup) {
            let failed = self.w.tabs[index].panes.get(handle).is_some_and(|pane| {
                pane.session.is_recording() && {
                    pane.session.wakeup_handled();
                    pane.session.recording_failure().is_some()
                }
            });
            if failed {
                let _ = self.stop_recording(id);
            }
        }
        // Output in the focused pane restarts the cursor blink; the phase is shared, so
        // only that of the window with the keyboard focus counts.
        if matches!(event, TermEvent::Wakeup)
            && index == self.w.active
            && handle == self.w.tabs[index].focus()
            && self.w.key == self.current
            && self.w.focused
        {
            self.restart_blink();
        }
        // Colour questions of programs are answered with the colours the pane is drawn in.
        let scheme = if matches!(event, TermEvent::ColorRequest(..)) {
            self.w.tabs[index]
                .panes
                .get(handle)
                .and_then(|pane| self.pane_scheme(pane))
        } else {
            None
        };
        if matches!(event, TermEvent::Wakeup) {
            return self.pane_wakeup(index, handle);
        }
        let Some(pane) = self.w.tabs[index].panes.get_mut(handle) else {
            return Task::none();
        };
        match event {
            // Titles are accepted as plain text only, sanitised and truncated. The latest change
            // waiting in the session wins (titles are coalesced, see `session::Listener`).
            TermEvent::Title(title) => {
                let latest = pane.session.take_title().unwrap_or(Some(title));
                pane.title = latest.map_or_else(String::new, |title| sanitize_title(&title));
            }
            TermEvent::ResetTitle => {
                let latest = pane.session.take_title().flatten();
                pane.title = latest.map_or_else(String::new, |title| sanitize_title(&title));
            }
            TermEvent::PtyWrite(text) => pane.session.write_answer(text.into_bytes()),
            TermEvent::ColorRequest(index, format) => {
                let palette = scheme.map_or_else(colors::palette, colors::palette_of);
                let answer =
                    color_answer(palette, index, pane.session.term.lock().colors(), &*format);
                pane.session.write_question_answer(answer.into_bytes());
            }
            TermEvent::TextAreaSizeRequest(format) => {
                pane.session
                    .write_question_answer(format(pane.session.window_size()).into_bytes());
            }
            TermEvent::Wakeup | TermEvent::Exit(_) | TermEvent::Bell => {}
        }
        Task::none()
    }

    /// New output in the pane at `handle` of tab `index`: progress, prompt, search, drawing and
    /// the commands the shell integration saw finish.
    fn pane_wakeup(&mut self, index: usize, handle: PaneId) -> Task<Message> {
        let maximised = self.w.tabs[index].panes.maximized() == Some(handle);
        let show_user_host = self.settings.terminal.highlight_user_host;
        let tab_progress = self.settings.extras.tab_progress;
        let metrics = self.metrics;
        let agents_on = self.agents_on();
        // The agent's hint "new output in a pane you read".
        self.agent_output_hint(handle);
        let Some(pane) = self.w.tabs[index].panes.get_mut(handle) else {
            return Task::none();
        };
        pane.session.wakeup_handled();
        // The progress its program reported (read even while the extra is
        // off, so nothing stale is shown when it is switched on).
        if let Some(progress) = pane.session.take_progress() {
            pane.progress = progress
                .filter(|_| tab_progress)
                .map(|progress| (progress, Instant::now()));
        }
        // The event loop wakes the window once more when it ends.
        if pane.session.take_dead_loop() {
            return self.end_dead_loop(index, handle);
        }
        // A program that ended in the foreground may have left its modes on; an ssh
        // connection that ended leaves no remote `user@host` in the header.
        if pane.watch_foreground() {
            pane.prompt.forget_remote_label(&pane.session.term.lock());
            pane.cache.clear();
        }
        // A coding agent in the foreground (see `modules/agents/app.rs`).
        pane.agent_output(agents_on, Instant::now());
        // A pane of a host shows images only with the setting for ssh panes
        // (ssh or tsh in the foreground is also checked when an image starts).
        pane.session
            .set_remote(pane.launch.is_some() || pane.tmux.is_some());
        // The prompt's user@host: it only colours and fills the header row.
        // A hidden tab's panes catch up when it is shown (`tab_shown`).
        // (A pane that waits for a command's end follows it in a hidden tab
        // too, see `done_notice.rs`.)
        if show_user_host {
            if index == self.w.active || pane.follows_prompt_hidden() {
                pane.follow_prompt(maximised, metrics);
            } else {
                pane.prompt_due = true;
            }
        }
        let prompt_back = pane.prompt_back(Instant::now());
        // A pane in a tab that is not shown is neither drawn nor searched now;
        // `tab_shown` catches up when its tab comes back.
        if index == self.w.active {
            // New output: update the matches of the open search (paced, see
            // `search::Pacer`); the terminal is locked only when a scan runs.
            if let Some(search) = &mut pane.search {
                if search.output(Instant::now()) {
                    search.refresh(&pane.session.term.lock());
                }
            }
            // During a flood the picture is rebuilt once per frame, not for every wake-up.
            if self.frame_pace.output(pane.id, Instant::now()) {
                pane.cache.clear();
            }
        } else if let Some(search) = &mut pane.search {
            search.output_unseen();
        }
        // Commands the shell integration saw finish.
        let pane_id = pane.id;
        let finished: Vec<_> = pane
            .session
            .take_finished()
            .into_iter()
            .map(|info| {
                Task::done(Message::CommandFinished {
                    pane: pane_id,
                    info,
                })
            })
            .collect();
        if let Some(duration) = prompt_back {
            self.prompt_ended(pane_id, duration);
        }
        // The input editor follows the prompt, the terminal's modes and the shell's line.
        let editor = self.editor_refresh(pane_id, false);
        // A password prompt in the focused pane: the offer of a saved password.
        let editor = Task::batch([editor, self.password_look(pane_id)]);
        if !finished.is_empty() {
            return Task::batch(finished.into_iter().chain([editor]));
        }
        editor
    }

    /// A key pressed in a window (not taken by a text field).
    fn key_message(&mut self, event: keyboard::Event) -> Task<Message> {
        // The raw key, for programs using the kitty keyboard protocol (see `kitty_app.rs`).
        let stroke = kitty_app::pressed(&event);
        let keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            text,
            repeat,
            ..
        } = event
        else {
            return Task::none();
        };
        self.modifiers = modifiers;
        self.restart_blink();
        let key = pressed_key(key, modified_key, physical_key, location, modifiers);
        // The panic button of the AI agent works everywhere, also with a dialog open.
        if let Some(task) = self.panic_key(&key, modifiers, text.as_deref()) {
            return task;
        }
        // A held Enter or Space never presses the buttons of a dialog again and again
        // (a confirmation that appeared under the finger would be answered at once).
        if repeat && matches!(key, Key::Named(Named::Enter | Named::Space)) && self.dialog_open() {
            return Task::none();
        }
        // A held shortcut acts once, unless repeating is what the action is for (moving,
        // zooming, the word keys): a held Ctrl+Shift+W must not close pane after pane.
        // The repeats are dropped, not typed: the first press did not reach the shell either.
        if repeat
            && self
                .key_command(&key, modifiers, text.as_deref())
                .is_some_and(|(id, _)| !self.command_repeats(&id))
        {
            return Task::none();
        }
        if debug_keys() {
            eprintln!(
                "patina: key {key:?} -> {:?}",
                self.key_command(&key, modifiers, text.as_deref())
            );
        }
        let keypad = keys::keypad_final(physical_key, location, &key);
        self.key_pressed(&key, modifiers, text.as_deref(), keypad, stroke)
    }

    /// A key a text field (search bar, name field, a card's field) captured: what it means
    /// beyond the field.
    fn search_key_message(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key,
            location,
            modifiers,
            text,
            ..
        } = event
        else {
            return Task::none();
        };
        self.modifiers = modifiers;
        let key = pressed_key(key, modified_key, physical_key, location, modifiers);
        if let Some(task) = self.panic_key(&key, modifiers, text.as_deref()) {
            return task;
        }
        // Escape drops a pane that is being moved or a dragged tab (nothing changes).
        if matches!(key, Key::Named(Named::Escape)) && self.escape_drags() {
            return Task::none();
        }
        // The question, dialog or card on top takes what the text fields captured
        // (see `modal.rs`).
        if let Some(modal) = self.top_modal(true) {
            return self.modal_key(modal, &key, modifiers, text.as_deref(), true);
        }
        // The broadcast menu's own keys still choose and move, should a text field
        // have kept the focus (its Enter does not send the input line meanwhile).
        if let Some(task) = self.broadcast_menu_key(&key, modifiers) {
            return task;
        }
        // An open context menu closes first (Escape only closes the menu).
        if self.w.menu.take().is_some()
            || self.w.profile_menu.take().is_some()
            || self.w.broadcast_menu.take().is_some()
            || self.w.tab_menu.take().is_some()
            || self.present.menu.take().is_some()
        {
            return Task::none();
        }
        // Enter and Escape in the name field of a tab.
        if let Some(task) = self.tab_rename_key(&key) {
            return task;
        }
        // Keys of the broadcast input line belong to it, not to the pane's fields.
        if self.w.input_line_focused {
            if matches!(key, Key::Named(Named::Escape)) {
                self.w.input_line_focused = false;
            }
            return Task::none();
        }
        let renaming = self.focused().rename.is_some();
        let searching = self.focused().search.is_some();
        let field_key = if renaming {
            self.rename_key(&key)
        } else if searching {
            self.search_key(&key, modifiers)
        } else {
            None
        };
        if let Some(task) = field_key {
            return task;
        }
        // The input field takes Ctrl+Shift+C / Ctrl+Shift+A as its own copy and
        // select all; the terminal's copy and select all still apply.
        if renaming || searching {
            if let Some(action @ (Action::Copy | Action::SelectAll)) =
                self.key_action(&key, modifiers, text.as_deref())
            {
                return self.run_action(action);
            }
        }
        Task::none()
    }

    fn update_message(&mut self, message: Message) -> Task<Message> {
        match message {
            // Unwrapped by `update`.
            Message::In(..) | Message::For(..) => {}
            Message::SettingsChanged(settings) => {
                let mut settings = (*settings).clamped();
                // Looser only with the vault unlocked, whichever page, import or reset asks:
                // whoever sits at a locked Patina may make it stricter, not open it for scripts.
                if settings.secrets.script_access < self.settings.secrets.script_access
                    && !self.secrets.is_unlocked()
                {
                    settings.secrets.script_access = self.settings.secrets.script_access;
                    self.show_toast(
                        tr("Unlock the vault to loosen the level for scripts.").to_owned(),
                    );
                }
                // A renamed layout keeps its workspaces.
                workspaces::follow_layout_renames(
                    &mut settings.workspaces.list,
                    &self.settings.layouts.list,
                    &settings.layouts.list,
                );
                if settings != self.settings {
                    let snippets_changed = settings.snippets != self.settings.snippets;
                    let rules_changed = settings.rules != self.settings.rules;
                    let tunnels_changed = settings.tunnels != self.settings.tunnels;
                    let workspaces_changed = settings.workspaces != self.settings.workspaces;
                    let old = std::mem::replace(&mut self.settings, settings);
                    let _ = self.follow_profile_renames(&old.profiles.list);
                    if snippets_changed {
                        self.save_snippets();
                    }
                    if rules_changed {
                        self.save_rules();
                        self.rules_rebuild();
                    }
                    if tunnels_changed {
                        self.save_tunnels();
                    }
                    if workspaces_changed {
                        self.follow_active_workspace(&old.workspaces);
                        self.save_workspaces();
                    }
                    self.save_config_and_layouts(&old);
                    self.apply_settings();
                    self.apply_extras(&old.extras, old.meter.clock);
                    self.sync_editor_settings(&old.editor, true);
                    self.plugin_setting_changed(&old);
                    return self.sync_plugins_setting();
                }
                return Task::none();
            }
            Message::BlinkTick => {
                self.blink_tick();
                return Task::none();
            }
            Message::AnimTick => {
                let now = Instant::now();
                for win in self.windows_mut() {
                    win.anims.prune(now);
                }
                return Task::none();
            }
            Message::PromptTick => {
                self.catch_up_prompts();
                return Task::none();
            }
            Message::FrameTick => {
                let due = self.frame_pace.take_due(Instant::now());
                if !due.is_empty() {
                    for win in self.windows() {
                        for tab in &win.tabs {
                            tab.panes
                                .iter()
                                .filter(|(_, pane)| due.contains(&pane.id))
                                .for_each(|(_, pane)| pane.cache.clear());
                        }
                    }
                }
                return Task::none();
            }
            Message::ToastTick => {
                self.expire_toasts(Instant::now());
                return Task::none();
            }
            Message::ToastDismiss => {
                self.w.toast = None;
                return Task::none();
            }
            Message::ToastJump(pane) => return self.toast_jump(pane),
            // Nothing to change: the redraw after it ends the flashes that are over (see
            // `extras_app::flashing`), and the timer stops with the last one.
            Message::BellTick => return Task::none(),
            Message::SelectScrollTick => {
                self.for_each_window(|app| app.select_scroll_step());
                return Task::none();
            }
            Message::FocusFollowTick => {
                self.follow_focus_tick(Instant::now());
                return Task::none();
            }
            Message::SchemeTick => {
                let now = Instant::now();
                if !self.scheme_watch_wanted()
                    || !colors::recheck_due(self.scheme_asked, self.scheme_in_flight, now)
                {
                    return Task::none();
                }
                // The watch polls only when it found no portal: gsettings alone answers.
                return self.start_scheme_question(now, colors::Ask::GsettingsOnly);
            }
            Message::SchemeDetected(detected) => {
                self.scheme_in_flight = false;
                // Nothing known yet and no usable answer: dark, as the detection itself falls back.
                let detected = detected.or_else(|| {
                    self.system_scheme
                        .is_none()
                        .then_some(colors::Scheme::PatinaDark)
                });
                if let Some(scheme) = detected {
                    self.system_scheme_known(scheme);
                }
                return Task::none();
            }
            // A question that is out stays out: its answer still comes.
            Message::SchemeChanged(scheme) => {
                self.system_scheme_known(scheme);
                return Task::none();
            }
            Message::SearchTick => {
                let now = Instant::now();
                // Only the tabs that are shown are searched (the others catch up in `tab_shown`).
                for win in self.windows_mut() {
                    let Some(tab) = win.tabs.get_mut(win.active) else {
                        continue;
                    };
                    for (_, pane) in tab.panes.iter_mut() {
                        if let Some(search) = &mut pane.search {
                            // The terminal is locked only for a scan; highlights are part of the
                            // cached drawing.
                            if search.due(now) {
                                search.refresh(&pane.session.term.lock());
                                pane.cache.clear();
                            }
                        }
                    }
                }
                return Task::none();
            }
            Message::SystemAnimations(answer) => {
                self.system_animations = answer;
                return Task::none();
            }
            Message::Meter(snapshot) => return self.meter_snapshot(snapshot),
            Message::MeterCardClose => {
                self.w.meter_card = false;
                return Task::none();
            }
            Message::Minimised(answer) => {
                if let Some(minimised) = answer {
                    self.w.minimised = minimised && !self.w.focused;
                    self.show_held_notice();
                }
                return Task::none();
            }
            Message::WindowFocus(focused) => {
                if focused {
                    self.w.minimised = false;
                    self.show_held_notice();
                    // The click that focused the window cannot approve a script's request.
                    self.secret_access.window_focused();
                    // The inventory files may have changed while the window was away.
                    self.reload_inventory();
                    rights_app::window_focused();
                }
                self.set_window_focus(focused);
                // Switching to another app leaves everything as it is, without a fade; a tab
                // being dragged goes back (its release may never arrive).
                self.settle_hover(!focused);
                if !focused {
                    self.w.tab_drag = None;
                    self.end_evidence_reveal();
                    return self.dropdown_blurred();
                }
                // The window the user works in now. With several windows, a focus change in
                // another one took the keyboard focus from this window's open field.
                self.make_current(self.w.key);
                if !self.parked.is_empty() {
                    return self.refocus_window();
                }
                return Task::none();
            }
            Message::PointerLeft => {
                self.settle_hover(true);
                self.w.hover_focus = None;
                self.w.dnd.pointer = None;
                self.end_evidence_reveal();
                // A dragged tab left the window (also where the window system reports no
                // positions outside it).
                if let Some(drag) = &mut self.w.tab_drag {
                    drag.set_outside(true);
                }
                return Task::none();
            }
            Message::TearLanded(position) => return self.tear_landed(position),
            Message::TearTimeout => return self.tear_timeout(),
            Message::Instance(request) => return self.instance_request(request),
            Message::SecretAccess(msg) => return self.secret_access_message(msg),
            Message::Rights(msg) => return self.rights_message(msg),
            Message::Monitor(screen) => return self.monitor_known(screen),
            Message::ScaleFactor(scale) => {
                if scale.is_finite() && scale > 0.0 {
                    self.last_scale = scale;
                }
                return Task::none();
            }
            Message::DropdownBlur => return self.dropdown_blur(),
            Message::Settings(message) => return self.settings_message(message),
            Message::SettingsClick => {
                return iced::advanced::widget::operate(focus::focused_text_field()).map(|id| {
                    Message::Settings(id.map_or(
                        settings_ui::Message::FieldBlurred,
                        settings_ui::Message::FieldFocused,
                    ))
                });
            }
            Message::Broadcast(message) => return self.broadcast_message(message),
            Message::HostDialog(message) => return self.host_dialog_message(message),
            Message::Picker(message) => return self.picker_message(message),
            Message::HostNotes(notes) => self.set_host_notes(&notes),
            Message::HostInfo(msg) => return self.host_info_message(msg),
            Message::Palette(message) => return self.palette_message(message),
            Message::AllSearch(message) => return self.all_search_message(message),
            Message::AllSearchRun(generation) => return self.all_search_run(generation),
            Message::AllSearchDone(results) => self.all_search_done(results),
            Message::Jobs(message) => return self.jobs_message(message),
            Message::Agents(message) => return self.agents_message(message),
            Message::Vpn(message) => return self.vpn_message(message),
            Message::Share(message) => return self.share_message(message),
            Message::RemoteDevices(message) => return self.remote_devices_message(message),
            Message::RemotePaths(message) => return self.remote_paths_message(message),
            Message::RemoteShells(message) => return self.remote_shells_message(message),
            Message::Library(message) => return self.library_message(message),
            Message::SnippetCard(message) => return self.snippet_card_message(message),
            Message::Sidebar(message) => return self.sidebar_message(message),
            Message::Preview(id, message) => return self.preview_message(id, message),
            Message::PreviewTick => return self.previews_tick(),
            Message::WhatsNew(message) => return self.whats_new_message(message),
            Message::Failures(message) => return self.failures_message(message),
            Message::Guard(message) => return self.guard_message(message),
            Message::Dnd(message) => return self.dnd_message(message),
            Message::Plugin(message) => return self.plugin_message(message),
            Message::Transfer(message) => return self.transfer_message(message),
            Message::LinkCard(message) => return self.link_card_message(message),
            Message::FileLinkOpened(outcome) => self.file_link_opened(outcome),
            Message::SnippetScope(message) => return self.snippet_scope_message(message),
            Message::Connection(message) => return self.connection_message(message),
            Message::Tunnel(message) => return self.tunnel_message(message),
            Message::Sharing(message) => return self.sharing_message(message),
            Message::TunnelTick => return self.tunnel_tick(),
            Message::Tmux(message) => return self.tmux_message(message),
            Message::NetProbed(state) => {
                if let Some(state) = state {
                    return self.net_probed(state);
                }
            }
            Message::ConfigPoll => {
                self.reload_themes();
                self.reload_settings();
                self.reload_snippets();
                self.reload_rules();
                self.reload_tunnels();
                self.reload_workspaces();
                self.reload_layouts();
                self.reload_selections();
                self.reload_inventory();
                return self.sync_plugins_setting();
            }
            Message::NoticesDismiss => {
                self.notices.clear();
                return Task::none();
            }
            Message::CrashHintCopy => {
                return match &self.crash_hint {
                    // Masked in presentation mode: the path names the user.
                    Some(path) => self.copy_to_clipboard(path.to_string_lossy().into_owned()),
                    None => Task::none(),
                };
            }
            Message::CrashHintDismiss => {
                if let Some(path) = self.crash_hint.take() {
                    if let Some(dir) = path.parent() {
                        if let Err(err) = crashlog::acknowledge(dir, &path) {
                            log::warn!("could not remember the dismissed crash report: {err}");
                        }
                    }
                }
                return Task::none();
            }
            Message::Recovery(message) => return self.recovery_message(message),
            message @ (Message::UpdateFound(_)
            | Message::UpdateAccept
            | Message::UpdateDismiss
            | Message::UpdateFinished(_)
            | Message::UpdateCheckDone(_)) => return self.update_banner_message(message),
            Message::Term(id, event) => return self.term_message(id, event),
            Message::View(id, event) => return self.update_view(id, event),
            Message::Key(event @ keyboard::Event::KeyPressed { .. }) => {
                return self.key_message(event);
            }
            Message::Key(event @ keyboard::Event::KeyReleased { .. }) => {
                // "Show original briefly" lasts while its key is held.
                self.end_evidence_reveal();
                return self.key_released(event);
            }
            Message::Key(keyboard::Event::ModifiersChanged(modifiers)) => {
                self.modifiers = modifiers
            }
            Message::SearchKey(event @ keyboard::Event::KeyPressed { .. }) => {
                return self.search_key_message(event);
            }
            Message::SearchKey(keyboard::Event::KeyReleased { .. }) => self.end_evidence_reveal(),
            Message::SearchKey(_) => {}
            Message::CommandFinished { pane, info } => {
                let triage = self.triage_command_finished(pane, &info);
                self.progress_ended(pane);
                self.git_command_finished(pane);
                let agent = Task::batch([self.agent_command_finished(pane, &info), triage]);
                self.rules.queue(rules_app::Queued::CommandEnd {
                    pane,
                    info: info.clone(),
                });
                self.plugin_event(patina_events::Event::BlockFinished {
                    pane: patina_ids::PaneId(pane),
                    block: info.block.id,
                    exit: info.exit,
                    millis: info
                        .duration
                        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
                });
                // A guessed block's end is no report of the shell: the watch of the done
                // notice reports such commands (no second notice, no desktop notification).
                if info.block.estimated {
                    return agent;
                }
                // The shell reported the end of its command: a watch left from an unmarked
                // prompt inside it (a remote shell that ended with it) is over too.
                if let Some(pane) = self.any_pane_mut(pane) {
                    pane.done_watch = None;
                }
                if let Some(duration) = info.duration {
                    let ended = done_notice::Ended {
                        exit: info.exit,
                        duration,
                        source: done_notice::Source::Marks,
                    };
                    self.long_command_ended(pane, ended, Some(&info));
                }
                return agent;
            }
            Message::BlockHeader { pane, block, op } => {
                return self.block_header_op(pane, block, op);
            }
            Message::BlockSaved(result, cut) => self.block_saved(result, cut),
            Message::ScrollbackSaved(result, cut) => self.scrollback_saved(result, cut),
            Message::Rules(message) => return self.rules_message(message),
            Message::Git(msg) => return self.git_message(msg),
            Message::Checks(msg) => return self.checks_message(msg),
            Message::CloseRequested => return self.request_close_window(),
            Message::QuitSignal => {
                log::info!("ending on a signal: the session is saved and recordings finish");
                // Nobody can be asked: kept shells keep running (the service ends with the login).
                self.persist_keep_on_signal();
                return self.quit();
            }
            Message::SecretsTick => {
                self.secrets_tick();
                // Serves the scripts once another Patina that did has ended.
                if self.secrets_on() {
                    modules::secrets::access::serve();
                }
            }
            Message::Secrets(message) => return self.secrets_message(message),
            Message::Housekeeping => {
                self.clip_expire();
                self.expire_progress(Instant::now());
                self.sweep_recordings_if_due(Instant::now());
                self.auto_record_panes();
                self.catch_up_prompts();
                self.save_session();
                self.recovery_housekeeping();
                let net = self.net_probe_task();
                return Task::batch([self.watch_connections(), net]);
            }
            Message::Search(id, msg) => return self.update_search(id, msg),
            Message::Rename(id, msg) => return self.update_rename(id, msg),
            Message::Editor(id, msg) => return self.editor_message(id, msg),
            Message::Paste(Some(text)) => {
                // While the search bar or the rename field is open, nothing reaches the
                // shell, also not from the context menu or a middle click.
                // Nor into a plugin view (no terminal; its fields take a paste themselves).
                if self.any_open(Modal::blocks_paste)
                    || self.focused().search.is_some()
                    || self.focused().rename.is_some()
                    || self.w.tab_rename.is_some()
                    || self.focused().is_content_only()
                {
                    return Task::none();
                }
                // The input editor that takes the keys takes the paste into its field.
                let text = match self.editor_takes_paste(text) {
                    Ok(task) => return task,
                    Err(text) => text,
                };
                let source = self.focused().id;
                return self.paste(source, text);
            }
            Message::Paste(None) => {}
            // tmux arranges a tmux tab: its dividers stay.
            Message::Shell(message) => return self.shell_message(message),
            Message::Customize(message) => return self.customize_message(message),
            Message::FocusPane(id) => self.plugin_view_focus(id),
            Message::Title(event) => return self.update_title(event),
            Message::TabMenu(message) => return self.tab_menu_message(message),
            Message::CloseConfirm(answer) => return self.close_confirm_message(answer),
            Message::GroupConfirm(answer) => return self.group_confirm_message(answer),
            Message::TabRenameClick => {
                return iced::advanced::widget::operate(focus::focused_text_field())
                    .map(Message::TabRenameFocus);
            }
            Message::TabRenameFocus(focused) => {
                // The click went elsewhere: the name is kept as typed.
                let kept = self
                    .w
                    .tab_rename
                    .as_ref()
                    .is_some_and(|(_, rename)| focused.as_ref() == Some(&rename.id));
                if !kept {
                    self.finish_tab_rename(true);
                }
            }
            Message::TabDragMove(position) => {
                let layout = self.strip();
                let x = titlebar::strip_x(position.x, self.w.tab_scroll);
                let outside = !self.inside_window(position);
                if let Some(drag) = &mut self.w.tab_drag {
                    drag.moved(x, &layout);
                    drag.set_outside(outside);
                }
            }
            Message::TabDragEnd => self.end_tab_drag(),
            Message::PaneDragPress(id) => self.press_pane_name(id),
            Message::PaneDragMove(point) => {
                if let Some(drag) = &mut self.w.pane_drag {
                    drag.moved(point);
                }
            }
            Message::PaneDragRelease => self.release_pane_name(),
            Message::PaneDrop(panedrag::Msg::Hover(id, zone)) => {
                if let Some(drag) = &mut self.w.pane_drag {
                    drag.hover(id, zone);
                }
            }
            Message::PaneRestore => self.toggle_maximise(),
            Message::RecordingStop(id) => return self.stop_recording_by_user(id),
            Message::Evidence(event) => return self.evidence_event(event),
            Message::Table(message) => return self.table_message(message),
            Message::OutDiff(message) => return self.outdiff_message(message),
            Message::Decoder(message) => return self.decoder_message(message),
            Message::Iocs(message) => return self.iocs_message(message),
            Message::Docs(message) => return self.docs_message(message),
            Message::Case(event) => {
                let task = self.case_event(event);
                self.timeline_sync_case();
                return task;
            }
            Message::Timeline(event) => return self.timeline_event(event),
            Message::Triage(event) => return self.triage_event(event),
            Message::CopyPromptHost(id) => return self.copy_prompt_host(id),
            Message::WindowResized(size) => {
                self.tmux_force_size();
                self.w.window_width = size.width;
                self.w.window_height = size.height;
                if !self.w.maximized {
                    self.w.size_before = self.w.normal_size;
                    self.w.normal_size = Some(size);
                }
                if let Some(palette) = &mut self.w.palette {
                    palette.set_visible(palette::visible_rows(size));
                }
                if let Some(card) = &mut self.w.all_search {
                    card.set_visible(palette::visible_rows(size));
                }
                return self.window_task(|id| {
                    iced::window::is_maximized(id)
                        .map(move |maximized| in_window(id, Message::Maximized(maximized)))
                });
            }
            Message::Maximized(maximized) => {
                // The resize just before was the maximising one: the size before it is kept.
                if maximized && !self.w.maximized {
                    if let Some(before) = self.w.size_before {
                        self.w.normal_size = Some(before);
                    }
                }
                self.w.maximized = maximized;
            }
            Message::Menu(message) => return self.menu_message(message),
            Message::ProfileMenu(message) => return self.profile_menu_message(message),
            Message::BroadcastMenu(message) => return self.broadcast_menu_message(message),
            Message::PresentMenu(message) => return self.present_menu_message(message),
            Message::BroadcastPick(message) => return self.broadcast_pick_message(message),
            Message::BroadcastCard(message) => return self.broadcast_card_message(message),
            Message::Compare(message) => return self.compare_message(message),
            Message::Watch(message) => return self.watch_message(message),
            Message::Password(message) => return self.password_message(message),
        }
        Task::none()
    }

    /// Copies the focused pane's selection to the clipboard (no selection, or one of blank
    /// cells only: nothing, the clipboard keeps what it has, as the greyed-out "Copy" says).
    fn copy_selection(&self) -> Task<Message> {
        match self.focused().session.copy_text(self.strip_prompts()) {
            Some(text) if !text.trim().is_empty() => self.copy_to_clipboard(text),
            _ => Task::none(),
        }
    }

    /// Selects the entire content of the focused pane, including scrollback,
    /// and puts it into the primary selection like a mouse selection does.
    fn select_all(&self) -> Task<Message> {
        let pane = self.focused();
        pane.session.select_all();
        pane.cache.clear();
        match pane.session.copy_text(self.strip_prompts()) {
            Some(text) if !text.is_empty() => self.copy_to_selection(text, self.copy_on_select()),
            _ => Task::none(),
        }
    }

    /// Carries out the choice made in the context menu and closes the menu.
    fn menu_message(&mut self, message: menu::Message) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        match message {
            menu::Message::Choose(action) => self.run_action(action),
            menu::Message::ToggleBroadcastPane(id) => {
                self.toggle_excluded(id);
                Task::none()
            }
            menu::Message::ToggleRecording(id) => self.toggle_recording(id),
            menu::Message::ToggleEditor(id) => self.toggle_editor(id),
            menu::Message::Block(op, target) => self.block_action(op, target),
            menu::Message::CopyMarkdown(pane) => self.copy_markdown(pane),
            menu::Message::Tunnels(pane) => self.open_tunnels_for_pane(pane),
            menu::Message::Vpn(pane) => self.vpn_message(vpn_app::Msg::Menu(pane)),
            menu::Message::Share(pane) => {
                self.share_message(remote::share::app::Msg::Open(Some(pane)))
            }
            menu::Message::Docs(pane) => self.host_docs(pane),
            menu::Message::OpenLink(pane) => self.menu_open_link(pane),
            menu::Message::CopyLink(pane) => self.menu_copy_link(pane),
            menu::Message::CopyIoc(pane) => self.menu_copy_ioc(pane, false),
            menu::Message::CopyIocDefanged(pane) => self.menu_copy_ioc(pane, true),
            menu::Message::DisconnectShared(pane) => {
                self.sharing_message(sshmux_app::Msg::Disconnect(pane))
            }
            menu::Message::PluginCommands => self.open_palette(Some(palette_entries::Kind::Plugin)),
            menu::Message::Plugin(index) => self.run_plugin_menu(index),
            menu::Message::Module(index) => self.run_module_menu(index),
            menu::Message::ResetTerminal(id) => self.reset_terminal(id),
            menu::Message::Watch(pane) => self.watch_menu(pane),
            menu::Message::AskAi(pane) => {
                self.ai_message(modules::ai::chat_app::Msg::AskSelection(pane))
            }
            menu::Message::Decode(pane) => self.open_decoder(pane),
            menu::Message::FindIocs(pane) => self.open_iocs(pane),
            menu::Message::PreviewFile(pane) => self.preview_selection(pane),
            menu::Message::AiLevel(pane) => {
                self.ai_message(modules::ai::chat_app::Msg::ChooseLevel(pane))
            }
            menu::Message::AiAssist(pane) => {
                self.agent_message(modules::ai::agent::app::Msg::OpenFor(pane))
            }
            menu::Message::SaveScrollback(_)
            | menu::Message::ViewScrollback(_)
            | menu::Message::ToggleBookmark(..) => self.scrollback_menu(message),
            menu::Message::Close => Task::none(),
        }
    }

    /// Copies the command or the output of a command block, or selects its output.
    fn block_action(&mut self, op: menu::BlockOp, target: menu::BlockRef) -> Task<Message> {
        // The entries of other modules on a block (the IOC card, the documentation) stay theirs.
        if !matches!(op, menu::BlockOp::Docs | menu::BlockOp::FindIocs)
            && !self.modules.is_enabled(modules::blocks::ID)
        {
            return Task::none();
        }
        let copy_on_select = self.copy_on_select();
        let strip = self.strip_prompts();
        let Some(pane) = self.pane_by_id(target.pane) else {
            return Task::none();
        };
        match op {
            menu::BlockOp::CopyCommand => match pane.session.block_command(target.block) {
                Some(text) if !text.is_empty() => self.copy_to_clipboard(text),
                _ => Task::none(),
            },
            menu::BlockOp::CopyOutput => match pane
                .session
                .block_output(target.block, blocks::MAX_TEXT_BYTES)
            {
                Some((text, cut)) => {
                    if cut {
                        self.add_notice(tr("The output is larger than 10 MB; only the first 10 MB were copied.").to_owned());
                    }
                    self.copy_to_clipboard(text)
                }
                None => Task::none(),
            },
            menu::BlockOp::CopyBlock | menu::BlockOp::CopyMarkdown => {
                self.copy_block(op == menu::BlockOp::CopyMarkdown, target)
            }
            menu::BlockOp::CopyEvidence => self.copy_block_evidence(target),
            menu::BlockOp::AddToCase => self.add_block_to_case(target),
            menu::BlockOp::SaveOutput => self.save_block_output(target),
            menu::BlockOp::RunAgain => self.rerun_block(target),
            menu::BlockOp::CreateRule => self.create_rule_from_block(target),
            menu::BlockOp::OpenTable => self.open_table(target),
            menu::BlockOp::FindIocs => self.open_block_iocs(target),
            menu::BlockOp::MarkCompare => self.mark_output(target),
            menu::BlockOp::CompareMarked => self.compare_with_marked(target),
            menu::BlockOp::AskAi => self.ai_message(modules::ai::chat_app::Msg::AskBlock(target)),
            menu::BlockOp::Docs => {
                self.docs_message(modules::ai::docs_card::Msg::Open(Some(target)))
            }
            menu::BlockOp::SelectOutput => {
                if !pane.session.select_block_output(target.block) {
                    return Task::none();
                }
                pane.cache.clear();
                // Like a mouse selection: into the primary selection, Ctrl+Shift+C copies it.
                match pane.session.copy_text(strip) {
                    Some(text) => self.copy_to_selection(text, copy_on_select),
                    None => Task::none(),
                }
            }
        }
    }

    /// The code behind the 65 commands that have an `Action` (see `commands_app.rs`: a command
    /// reaches it only after `Registry::authorize`).
    fn run_action_handler(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Search => return self.open_search(),
            Action::SearchAllPanes => return self.toggle_all_search(),
            Action::JobOverview => return self.toggle_jobs(),
            Action::RenamePane => return self.open_rename(),
            Action::RenameTab => return self.open_tab_rename(self.tab().id),
            Action::CloseTab => return self.close_tabs_checked(vec![self.tab().id]),
            Action::ZoomIn => self.zoom(Zoom::In),
            Action::ZoomOut => self.zoom(Zoom::Out),
            Action::ZoomReset => self.zoom(Zoom::Reset),
            Action::Copy => return self.copy_selection(),
            Action::Paste => return iced::clipboard::read().map(Message::Paste),
            Action::SelectAll => return self.select_all(),
            Action::SplitBelow => self.split_focused(Axis::Horizontal),
            Action::SplitBeside => self.split_focused(Axis::Vertical),
            Action::ClosePane => return self.close_pane(self.tab().focus()),
            Action::MaximizePane => self.toggle_maximise(),
            Action::FocusLeft => self.focus_neighbor(Direction::Left),
            Action::FocusRight => self.focus_neighbor(Direction::Right),
            Action::FocusUp => self.focus_neighbor(Direction::Up),
            Action::FocusDown => self.focus_neighbor(Direction::Down),
            Action::MovePaneLeft => self.move_focused_pane(Direction::Left),
            Action::MovePaneRight => self.move_focused_pane(Direction::Right),
            Action::MovePaneUp => self.move_focused_pane(Direction::Up),
            Action::MovePaneDown => self.move_focused_pane(Direction::Down),
            Action::FocusBars => self.focus_bars(),
            Action::NewTab => self.new_tab(),
            Action::NewWindow => {
                let cwd = self.focused().session.working_directory();
                return self.open_window(cwd);
            }
            Action::NextTab => self.step_tab(1),
            Action::PrevTab => self.step_tab(-1),
            Action::MoveTabLeft => self.move_active_tab(-1),
            Action::MoveTabRight => self.move_active_tab(1),
            Action::OpenSettings => self.open_settings(),
            Action::OpenHostList => return self.open_host_dialog(),
            Action::OpenSnippets => return self.open_snippets(),
            Action::ToggleEditor => return self.toggle_editor(self.focused().id),
            Action::ConnectToHost => return self.toggle_picker(),
            Action::CommandPalette => return self.toggle_palette(),
            Action::ShowShortcuts
            | Action::ReopenClosed
            | Action::ToggleBookmark
            | Action::PrevBookmark
            | Action::NextBookmark => return self.run_comfort_action(action),
            Action::SwitchWorkspace => return self.open_workspace_picker(),
            Action::PauseAutomatic => return self.toggle_automatic_pause(),
            Action::ToggleRunbooks => return self.toggle_sidebar(sidebar::Panel::Runbooks),
            Action::ToggleHostCockpit => return self.toggle_sidebar(sidebar::Panel::Hosts),
            Action::TogglePluginPanel => return self.plugin_panel_shortcut(),
            Action::ContextMenu => return self.open_menu_from_keyboard(),
            Action::PrevPrompt => self.jump_block(false, false),
            Action::NextPrompt => self.jump_block(true, false),
            Action::PrevFailedPrompt => self.jump_block(false, true),
            Action::NextFailedPrompt => self.jump_block(true, true),
            Action::DeleteWordLeft
            | Action::DeleteWordRight
            | Action::WordLeft
            | Action::WordRight => {
                return self.type_word_action(action);
            }
        }
        Task::none()
    }

    /// Opens the context menu of the focused pane from the keyboard (the Menu key, Shift+F10)
    /// with its first entry highlighted: below the text cursor, or in the middle of the pane
    /// while the cursor is hidden or scrolled out of view. While a name field, the search bar
    /// or the broadcast input line is open, the key only puts the focus back into it.
    fn open_menu_from_keyboard(&mut self) -> Task<Message> {
        if let Some(task) = self.refocus_open_field() {
            return task;
        }
        // With a selected block, its entries are in the menu.
        let pane = self.focused();
        let state_pane = pane.id;
        let block = pane.selected_finished_block().map(|block| menu::BlockRef {
            pane: pane.id,
            block,
        });
        let scrollback = modules::blocks::app::scrollback_entries(
            pane,
            self.view_env.viewer_name().is_some(),
            None,
        );
        let mut state = Self::pane_menu(
            pane,
            iced::Point::ORIGIN,
            block,
            self.menu_copy_extras(),
            scrollback,
        );
        self.finish_menu(state_pane, &mut state);
        state.position = self.keyboard_menu_position(menu::size(&state, &self.keymap));
        self.w.menu_highlight = menu::edge_highlight(&menu::choices(&state, &self.keymap), false);
        self.w.menu = Some(state);
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.tab_menu = None;
        Task::none()
    }

    /// The context menu of `pane` at `position`, with the entries of the command `block` under
    /// the pointer, if any. "Exclude from broadcast" is there for a member of a broadcast.
    fn pane_menu(
        pane: &Pane,
        position: iced::Point,
        block: Option<menu::BlockRef>,
        copy: Option<menu::CopyExtras>,
        scrollback: Option<menu::Scrollback>,
    ) -> menu::State {
        let id = pane.id;
        menu::State {
            can_copy: pane.session.has_copyable_selection(),
            broadcast: pane.ring.is_some().then_some((id, pane.broadcast_excluded)),
            recording: Self::can_record(pane).then_some((id, pane.session.is_recording())),
            block,
            copy_extras: copy.map(|copy| (id, copy)),
            rerun: block.is_some_and(|block| pane.rerun_command(block.block).is_ok()),
            block_output: block.is_some_and(|block| pane.session.block_has_output(block.block)),
            scrollback,
            shared: (pane.shared && pane.launch.is_some()).then_some(id),
            reset: Some(id),
            ..menu::State::at(position)
        }
    }

    /// Where the keyboard opens a context menu of size `menu` for the focused pane (window
    /// coordinates): at the left edge of the text cursor, just below its line, or just above
    /// it where the menu does not fit below (the prompt on the last row stays visible);
    /// without a cursor on screen in the middle of the pane; before the pane was ever drawn
    /// in the middle of the window.
    fn keyboard_menu_position(&self, menu: Size) -> iced::Point {
        let pane = self.focused();
        let Some(origin) = pane.origin.get() else {
            return iced::Point::new(self.w.window_width / 2.0, self.w.window_height / 2.0);
        };
        match pane.session.cursor_on_screen() {
            Some((row, column)) => {
                let metrics = pane.metrics(self.metrics);
                let top = origin.y + row as f32 * metrics.height;
                let below = top + metrics.height;
                let y = if below + menu.height > self.w.window_height && top >= menu.height {
                    top - menu.height
                } else {
                    below
                };
                iced::Point::new(origin.x + column as f32 * metrics.width, y)
            }
            None => iced::Point::new(
                origin.x + pane.area.width / 2.0,
                origin.y + pane.area.height / 2.0,
            ),
        }
    }

    /// While an input field is open (the name field of a tab or of the focused pane, its
    /// search bar, the broadcast input line that has the keys), the task that gives it the
    /// keyboard focus back; `None` without one.
    fn refocus_open_field(&self) -> Option<Task<Message>> {
        self.open_field()
            .map(|id| iced::widget::operation::focus(id.clone()))
    }

    /// The open input field `refocus_open_field` gives the focus back to.
    fn open_field(&self) -> Option<&iced::widget::Id> {
        let pane = self.focused();
        // Only a line that is shown: a tab that stopped broadcasting has none.
        let line = self
            .w
            .input_line_focused
            .then(|| self.tab())
            .filter(|tab| tab.broadcasting())
            .and_then(|tab| tab.input_line.as_ref().map(|line| &line.id));
        self.w
            .tab_rename
            .as_ref()
            .map(|(_, rename)| &rename.id)
            .or(pane.rename.as_ref().map(|rename| &rename.id))
            .or(pane.search.as_ref().map(|search| &search.id))
            .or(line)
    }

    /// Types the readline sequence of a word editing action into the focused
    /// pane, exactly like a key press. While an input field is open nothing
    /// reaches the shell; the key puts the focus back into the field.
    fn type_word_action(&mut self, action: Action) -> Task<Message> {
        let Some(bytes) = action.shell_bytes() else {
            return Task::none();
        };
        if let Some(task) = self.refocus_open_field() {
            return task;
        }
        self.write_input(bytes.to_vec())
    }

    /// [`App::type_word_action`] for the key that was pressed. While broadcasting, a pane in a
    /// full-screen program gets the key itself (its normal encoding, or what its program asked
    /// for), as it would without the shortcut: `ESC d` would make vim leave insert mode and
    /// start a delete. Whether the shortcut applies is judged on the focused pane alone.
    fn type_word_key(
        &mut self,
        action: Action,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        keypad: Option<u8>,
        stroke: Option<kitty_keys::Stroke>,
    ) -> Task<Message> {
        let Some(bytes) = action.shell_bytes() else {
            return Task::none();
        };
        if let Some(task) = self.refocus_open_field() {
            return task;
        }
        let origin = Origin::Typed(self.focused().id);
        let (full, shells): (Vec<PaneId>, Vec<PaneId>) =
            self.input_targets(origin).into_iter().partition(|id| {
                self.any_pane(*id).is_some_and(|pane| {
                    pane.session
                        .mode()
                        .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
                })
            });
        let Some(mode) = full
            .first()
            .and_then(|id| self.any_pane(*id))
            .map(|pane| pane.session.mode())
        else {
            return self.write_input(bytes.to_vec());
        };
        if !self.send_input_to(&shells, bytes, origin) {
            return Task::none();
        }
        let legacy = keypad
            .and_then(|last| keys::encode_keypad(last, modifiers, mode))
            .or_else(|| keys::encode(key, modifiers, text, mode));
        match stroke {
            Some(stroke) => self.write_key_to(&full, legacy, stroke),
            None => {
                if let Some(legacy) = legacy {
                    self.send_input_to(&full, &legacy, origin);
                }
                Task::none()
            }
        }
    }

    /// Moves the focus to the neighboring pane in the visible tab, if there is one. Moving away from a maximised pane
    /// shows all panes again first (the neighbour is found in the full layout), as tmux does.
    fn focus_neighbor(&mut self, direction: Direction) {
        let tab = self.tab();
        if let Some(next) = tab.panes.adjacent(tab.focus(), direction) {
            self.set_focus(next);
            // The keyboard goes with the focus, out of a dock panel into the pane.
            self.w.sidebar.focused = false;
        }
    }

    /// Swaps the focused pane with its neighbour in `direction` (the keyboard way to drag a pane
    /// by its name). The focus stays with the pane. Nothing happens at the edge, with a single
    /// pane or while a pane is maximised.
    fn move_focused_pane(&mut self, direction: Direction) {
        if self.tmux_guard() {
            return;
        }
        let tab = self.tab_mut();
        if tab.panes.maximized().is_some() {
            return;
        }
        let focus = tab.focus();
        if panelayout::swap_with_neighbour(&mut tab.panes, focus, direction) {
            tab.panes.iter().for_each(|(_, pane)| pane.cache.clear());
        }
    }

    /// Puts the keyboard focus on the buttons of the notice, crash and update bars: Tab and
    /// Shift+Tab move, Enter and Space press, Escape (or any other key) leaves. Nothing if
    /// there is no bar.
    fn focus_bars(&mut self) {
        let slots = focus::slots(focus::Scope::Bars);
        let mut ring = focus::Ring::default();
        if ring.key(&Key::Named(Named::Tab), Modifiers::empty(), &slots) == focus::Effect::Moved {
            self.w.bar_focus = Some(ring);
        }
    }

    /// Keys while the bars have the keyboard focus. `None`: the key leaves the focus mode
    /// and goes on as usual.
    fn bar_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let mut ring = self.w.bar_focus.take()?;
        let slots = focus::slots(focus::Scope::Bars);
        match ring.key(key, modifiers, &slots) {
            focus::Effect::Moved => {
                self.w.bar_focus = Some(ring);
                Some(Task::none())
            }
            focus::Effect::Press(index) | focus::Effect::Choose(index) => {
                // One press, then the focus goes back to the terminal.
                let message = focus::press::<Message>(focus::Scope::Bars, index)?;
                Some(self.update_message(message))
            }
            focus::Effect::Adjust(..) => None,
            focus::Effect::Ignored if matches!(key, Key::Named(Named::Escape)) => {
                Some(Task::none())
            }
            focus::Effect::Ignored => None,
        }
    }

    /// Opens the menu of profiles below the "+" button.
    fn open_profile_menu(&mut self) {
        self.w.menu = None;
        self.w.broadcast_menu = None;
        self.w.input_line_focused = false;
        let origin = titlebar::profile_menu_origin(&self.strip());
        self.w.profile_menu = Some(
            profile_menu::State::new(origin, &self.settings.profiles)
                .with_layouts(&self.settings.layouts),
        );
    }

    /// A click in the menu of profiles: close it and open the tab (or the layout's tabs).
    fn profile_menu_message(&mut self, message: profile_menu::Message) -> Task<Message> {
        if let profile_menu::Message::Scroll(rows) = message {
            if let Some(state) = &mut self.w.profile_menu {
                profile_menu::scroll(state, rows);
            }
            return Task::none();
        }
        self.w.profile_menu = None;
        match message {
            profile_menu::Message::Close | profile_menu::Message::Scroll(_) => {}
            profile_menu::Message::Choose(name) => self.new_tab_with(Some(&name)),
            profile_menu::Message::OpenLayout(name) => return self.open_layout(&name),
        }
        Task::none()
    }

    /// Keys of the open menu of profiles (see `profile_menu::key`); `None` for any other key,
    /// which closes the menu.
    fn profile_menu_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let state = self.w.profile_menu.as_mut()?;
        match profile_menu::key(state, key, modifiers) {
            profile_menu::Step::Moved => Some(Task::none()),
            profile_menu::Step::Choose(name) => {
                Some(self.profile_menu_message(profile_menu::Message::Choose(name)))
            }
            profile_menu::Step::OpenLayout(name) => {
                Some(self.profile_menu_message(profile_menu::Message::OpenLayout(name)))
            }
            profile_menu::Step::Close => {
                self.w.profile_menu = None;
                Some(Task::none())
            }
            profile_menu::Step::Other => None,
        }
    }

    /// Is a dialog or card with buttons open (one that Enter and Space operate)?
    fn dialog_open(&self) -> bool {
        self.any_open(Modal::is_dialog)
    }

    /// Is there a bar with buttons (notices, crash hint, update offer)?
    fn bars_present(&self) -> bool {
        !self.notices.is_empty()
            || self.crash_hint.is_some()
            || self.recovery.offer.is_some()
            || !matches!(self.update, UpdateState::Idle | UpdateState::Installing(_))
    }

    /// Opens the settings dialog (one at a time) above everything else.
    fn open_settings(&mut self) {
        self.w.menu = None;
        self.w.profile_menu = None;
        // There is one settings dialog: opened in another window, it moves there.
        if self.settings_window != Some(self.w.key) {
            focus::clear(focus::Scope::Settings);
            self.settings_window = Some(self.w.key);
            if let Some(dialog) = &mut self.settings_dialog {
                dialog.stop_drag();
            }
        }
        if self.settings_dialog.is_none() {
            focus::clear(focus::Scope::Settings);
            let mut dialog = settings_ui::State::new();
            // The pages of the running plugins come in `plugin_page_refresh`.
            let (active, texts, set) = self.settings_active();
            dialog.set_active(&active, &texts, &self.settings, &set);
            dialog.modules.set_rows(self.modules.rows());
            self.plugins.page_seen = u64::MAX;
            dialog.settings_reloaded(&self.settings);
            dialog.selections.open(&self.selections.list);
            dialog.editor.file_left = self.editor_history.file_left();
            dialog.editor.show(self.editor_history.hosts());
            self.settings_dialog = Some(dialog);
            self.update_check = self.update_check.reopened();
        }
        self.ai_page_refresh();
        let context = self.snippet_context();
        let sharing_note = self.sharing_note();
        let checks = self.checks_available();
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.snippets.context = Some(context);
            dialog.hosts.sharing_note = sharing_note;
            dialog.hosts.checks.available = checks;
        }
        self.plugin_page_refresh();
        self.vpn_page_refresh();
        self.secrets_page_refresh();
        self.remote_devices_refresh();
        self.remote_paths_refresh();
        self.library_page_refresh();
    }

    /// "Check for updates now": one check, also with the automatic check switched off.
    /// `allowed` is `updater::enabled()` (off in debug builds and with `PATINA_NO_UPDATE=1`).
    /// The task only reaches the network when it runs.
    fn start_update_check(&mut self, allowed: bool) -> Task<Message> {
        if !allowed || self.update_check == update_check::ManualCheck::Checking {
            return Task::none();
        }
        self.update_check = update_check::ManualCheck::Checking;
        Task::perform(
            async {
                updater::blocking(updater::check)
                    .await
                    .and_then(|result| result)
            },
            Message::UpdateCheckDone,
        )
    }

    /// The manual check is done: its result on the General page. A newer version also opens
    /// the banner (the check was asked for): even after "Later" for it, and in place of a
    /// failed update or an installed older version, but not while an update is being installed.
    fn update_check_done(&mut self, result: Result<Option<updater::Available>, String>) {
        let check = update_check::finished(result, self.update_installed.as_deref());
        if let update_check::ManualCheck::Found(available) = &check {
            let replace = match &self.update {
                UpdateState::Installing(_) => false,
                UpdateState::Installed(version) => updater::is_newer(&available.version, version),
                UpdateState::Idle | UpdateState::Available(_) | UpdateState::Failed(_) => true,
            };
            if replace {
                self.update_dismissed = None;
                self.update = UpdateState::Available(available.clone());
            }
        }
        self.update_check = check;
        self.update_check_follow_banner();
    }

    /// The banner changed: the result line of the manual check points to "Update now" only
    /// while the banner offers that version.
    fn update_check_follow_banner(&mut self) {
        let offered = match &self.update {
            UpdateState::Available(available) => Some(available),
            _ => None,
        };
        self.update_check = self
            .update_check
            .follow_banner(offered, self.update_installed.as_deref());
    }

    /// The focused pane for the preview "Matches the current pane" on the snippets page.
    fn snippet_context(&self) -> settings_snippets::PaneContext {
        let pane = self.focused();
        let target = self.scope_target(self.tab(), pane);
        settings_snippets::PaneContext {
            label: target
                .hosts
                .first()
                .cloned()
                .unwrap_or_else(|| tr("local").to_owned()),
            target,
            lists: crate::inventory_lists::saved(),
        }
    }

    /// Handles a message of the settings dialog; changes go through `SettingsChanged`.
    fn settings_message(&mut self, message: settings_ui::Message) -> Task<Message> {
        let Some(dialog) = &mut self.settings_dialog else {
            return Task::none();
        };
        // The AI page asks the keyring where the keys stand when it shows up.
        let ai_page = message == settings_ui::Message::Select(settings_ui::Category::Ai)
            && dialog.category != settings_ui::Category::Ai;
        let outcome = dialog.update(message, &self.settings, &self.keymap);
        // Texts of plugin settings that were flushed along (a page was left).
        let flushed_plugins = dialog.take_plugin_changes();
        // A selection that moved out of its list box (added, copied, moved) is scrolled to.
        let reveal = dialog.take_reveal().map_or_else(Task::none, |(id, y)| {
            iced::widget::operation::scroll_to(
                id,
                iced::widget::operation::AbsoluteOffset { x: 0.0, y },
            )
        });
        // An "Advanced" block that opened (and later a search target) is scrolled into view.
        let scroll = dialog
            .take_scroll_to()
            .into_iter()
            .fold(Task::none(), |task, id| {
                task.chain(focus::scroll_into_view(
                    settings_ui::PAGE_SCROLL.into(),
                    id.into(),
                ))
            });
        let saved_notes = dialog.hosts.take_saved_notes();
        let inventory_changed = dialog.hosts.inventory.take_changed();
        // The Plugins page shows the application's plugins (after it was chosen, too), the
        // Export & Import page what the application did.
        self.plugin_page_refresh();
        self.transfer_page_refresh();
        self.rules_page_refresh();
        self.secrets_page_refresh();
        if let Some(notes) = saved_notes {
            self.set_host_notes(&hosts::lists::Notes::new(&notes));
        }
        if let Some(rescan) = inventory_changed {
            self.inventory_changed(rescan);
        }
        let task = self.settings_outcome(outcome);
        // The Tunnels page offers the hosts of the host sources.
        let hosts = self.tunnel_hosts_task();
        let keys = if ai_page {
            self.ai_settings_opened()
        } else {
            self.ai_page_refresh();
            Task::none()
        };
        let repos = self.plugin_repos_load();
        let plugins = self.plugin_setting_changes(flushed_plugins);
        Task::batch([task, reveal, scroll, hosts, keys, repos, plugins])
    }

    /// What the application does for an outcome of the settings dialog.
    fn settings_outcome(&mut self, outcome: settings_ui::Outcome) -> Task<Message> {
        match outcome {
            settings_ui::Outcome::Nothing => Task::none(),
            settings_ui::Outcome::Close => self.close_settings_now(),
            settings_ui::Outcome::Many(list) => Task::batch(
                list.into_iter()
                    .map(|outcome| self.settings_outcome(outcome)),
            ),
            // The dialog is gone by now (answered "Apply" or "Discard"): the quit goes on.
            settings_ui::Outcome::Quit => self.request_close_window(),
            settings_ui::Outcome::Apply(settings) => {
                let task = self.update_message(Message::settings_changed(settings));
                if let Some(dialog) = &mut self.settings_dialog {
                    dialog.rules.after_apply(&self.settings);
                }
                self.plugin_page_refresh();
                self.rules_page_refresh();
                task
            }
            // Settings of plugins (the pages they added).
            settings_ui::Outcome::Extra(changes) => self.plugin_setting_changes(changes),
            settings_ui::Outcome::Modules(request) => self.modules_request(request),
            settings_ui::Outcome::Rules(request) => self.rules_request(request),
            settings_ui::Outcome::Plugins(request) => self.plugin_request(request),
            settings_ui::Outcome::Ai(request) => self.ai_settings_request(request),
            settings_ui::Outcome::Broadcast(request) => self.broadcast_settings_request(request),
            settings_ui::Outcome::Editor(request) => self.editor_settings_request(request),
            settings_ui::Outcome::Transfer(request) => self.transfer_request(request),
            settings_ui::Outcome::DeleteSearchIndex => self.search_delete_index(),
            settings_ui::Outcome::Vpn(request) => self.vpn_request(request),
            settings_ui::Outcome::Secrets(request) => self.secrets_request(request),
            settings_ui::Outcome::RemoteDevices(request) => self.remote_devices_request(request),
            settings_ui::Outcome::RemotePaths(request) => self.remote_paths_request(request),
            settings_ui::Outcome::Library(request) => self.library_request(request),
            settings_ui::Outcome::CheckUpdates => self.start_update_check(updater::enabled()),
            settings_ui::Outcome::Copy(text) => self.copy_to_clipboard(text),
            settings_ui::Outcome::EvidenceLogs => {
                let close = self.close_settings_now();
                Task::batch([close, self.open_evidence_logs()])
            }
        }
    }

    /// The settings dialog is open in the acting window.
    fn settings_here(&self) -> bool {
        self.settings_dialog.is_some() && self.settings_window == Some(self.w.key)
    }

    /// Closes the settings dialog; with changes waiting on a confirm page the dialog
    /// "Unsaved changes" asks first instead (Escape, the close button, the settings shortcut).
    fn close_settings(&mut self) -> Task<Message> {
        if self.settings_ask_before(settings_save::Then::Close) {
            return Task::none();
        }
        self.close_settings_now()
    }

    /// The dialog "Unsaved changes" opened because of `then` (`true`): nothing happens until it
    /// is answered.
    pub(crate) fn settings_ask_before(&mut self, then: settings_save::Then) -> bool {
        let settings = self.settings.clone();
        self.settings_dialog
            .as_mut()
            .is_some_and(|dialog| dialog.ask_before_leaving(then, &settings))
    }

    /// Closes the settings dialog; text edits that wait to be applied are applied first.
    fn close_settings_now(&mut self) -> Task<Message> {
        self.settings_window = None;
        let mut plugin_changes = Vec::new();
        let pending = self.settings_dialog.take().and_then(|mut dialog| {
            let pending = dialog.finish(&self.settings);
            plugin_changes = dialog.take_plugin_changes();
            pending
        });
        let plugins = self.plugin_setting_changes(plugin_changes);
        let applied = pending.map_or_else(Task::none, |settings| {
            self.update_message(Message::settings_changed(settings))
        });
        Task::batch([plugins, applied])
    }

    /// Keys while the settings dialog is open: nothing reaches the shell. Escape and the
    /// settings shortcut close the dialog; zoom keeps working (the page shows the new size).
    fn dialog_key(&mut self, key: &Key, modifiers: Modifiers, text: Option<&str>) -> Task<Message> {
        // The shortcut editor records the next key press instead of acting on it.
        if let Some(dialog) = self
            .settings_dialog
            .as_mut()
            .filter(|dialog| settings_keys::capturing(&dialog.keys))
        {
            if let Some(keys) =
                settings_keys::handle_key(&mut dialog.keys, &self.keymap, key, modifiers)
            {
                let settings = settings_ui::Change::Keys(keys).applied_to(&self.settings);
                return self.update_message(Message::settings_changed(settings));
            }
            return Task::none();
        }
        // "Unsaved changes" asks: its buttons take the keys (Escape cancels).
        if let Some(dialog) = self.settings_dialog.as_mut().filter(|d| d.is_leaving()) {
            return match dialog.leaving_key(key, modifiers) {
                Some(message) => self.settings_message(message),
                None => Task::none(),
            };
        }
        if matches!(key, Key::Named(Named::Escape)) {
            // The first Escape only leaves a text field the keyboard focus moved into.
            if self
                .settings_dialog
                .as_mut()
                .is_some_and(settings_ui::State::escape_consumed)
            {
                return Task::none();
            }
            return self.close_settings();
        }
        // Tab, Shift+Tab, the arrow keys, Enter and Space operate the controls.
        if let Some(dialog) = self.settings_dialog.as_mut() {
            let (message, task) = dialog.key(key, modifiers);
            let task = task.map(Message::Settings);
            if let Some(message) = message {
                return Task::batch([task, self.settings_message(message)]);
            }
            if (modifiers.is_empty() || modifiers == Modifiers::SHIFT)
                && matches!(
                    key,
                    Key::Named(
                        Named::Tab
                            | Named::Enter
                            | Named::Space
                            | Named::ArrowLeft
                            | Named::ArrowRight
                            | Named::ArrowUp
                            | Named::ArrowDown
                    )
                )
            {
                return task;
            }
        }
        match self.key_action(key, modifiers, text) {
            Some(Action::OpenSettings) => return self.close_settings(),
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                return self.run_action(action)
            }
            _ => {}
        }
        // Ctrl+F, only here: the search field of the dialog; so is "/" outside a text field.
        let typing = self
            .settings_dialog
            .as_ref()
            .is_some_and(|dialog| dialog.focus.in_text());
        let slash = modifiers.is_empty()
            && !typing
            && matches!(key, Key::Character(c) if c.as_str() == "/");
        if slash || settings_ui::State::is_search_chord(key, modifiers) {
            return self.focus_settings_search();
        }
        Task::none()
    }

    /// Ctrl+F in the settings dialog: the keyboard focus moves to its search field.
    pub(crate) fn focus_settings_search(&mut self) -> Task<Message> {
        let Some(dialog) = &mut self.settings_dialog else {
            return Task::none();
        };
        dialog.focus_search();
        iced::widget::operation::focus(iced::widget::Id::from(settings_ui::SEARCH_FIELD))
    }

    /// Keys of the open context menu: the arrow keys move the highlight (wrapping, skipping
    /// disabled rows), Home and End jump, Enter and Space choose the highlighted row. `None`
    /// if the key is not one of those (or Enter and Space with nothing highlighted), so the
    /// caller closes the menu as for any other key.
    fn menu_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let state = self.w.menu?;
        if modifiers.control() || modifiers.alt() || modifiers.logo() {
            return None;
        }
        let choices = menu::choices(&state, &self.keymap);
        match key {
            Key::Named(Named::ArrowDown) => {
                self.w.menu_highlight = menu::step_highlight(&choices, self.w.menu_highlight, 1)
            }
            Key::Named(Named::ArrowUp) => {
                self.w.menu_highlight = menu::step_highlight(&choices, self.w.menu_highlight, -1)
            }
            Key::Named(Named::Home) => {
                self.w.menu_highlight = menu::edge_highlight(&choices, false)
            }
            Key::Named(Named::End) => self.w.menu_highlight = menu::edge_highlight(&choices, true),
            Key::Named(Named::Enter | Named::Space) => {
                let message = self
                    .w
                    .menu_highlight
                    .and_then(|index| choices.get(index).copied().flatten())?;
                return Some(self.menu_message(message));
            }
            _ => return None,
        }
        // A menu taller than the window scrolls with the highlight.
        if let Some(index) = self.w.menu_highlight {
            let window = Size::new(self.w.window_width, self.w.window_height);
            return Some(menu::scroll_to_row(&state, &self.keymap, window, index));
        }
        Some(Task::none())
    }

    /// `keypad`: the application keypad final byte if the key is a keypad key (`keys::keypad_final`).
    /// `stroke`: the raw key for the kitty keyboard protocol (`None`: classic bytes only).
    fn key_pressed(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        keypad: Option<u8>,
        stroke: Option<kitty_keys::Stroke>,
    ) -> Task<Message> {
        // Escape drops a pane that is being moved by its name, or a dragged tab (nothing changes).
        if matches!(key, Key::Named(Named::Escape)) && self.escape_drags() {
            return Task::none();
        }
        // A question, dialog or card takes every key (see `modal.rs`): nothing reaches a shell.
        if let Some(modal) = self.top_modal(false) {
            return self.modal_key(modal, key, modifiers, text, false);
        }
        // Customise mode takes every key: nothing reaches a shell.
        if let Some(task) = self.customize_key(key, modifiers) {
            return task;
        }
        // The bars have the keyboard focus (Ctrl+Shift+N): Tab moves, Enter presses, Escape leaves.
        if self.w.bar_focus.is_some() {
            if let Some(task) = self.bar_key(key, modifiers) {
                return task;
            }
        }
        // The sidebar has the keyboard: only shortcuts pass.
        if let Some(task) = self.sidebar_key(key, modifiers, text) {
            return task;
        }
        // Escape closes the meter's detail card (other keys go on to the terminal).
        if self.w.meter_card && matches!(key, Key::Named(Named::Escape)) {
            self.w.meter_card = false;
            return Task::none();
        }
        // The menu of profiles and the menu of a tab work like the context menu.
        if let Some(task) = self.profile_menu_key(key, modifiers) {
            return task;
        }
        if let Some(task) = self.broadcast_menu_key(key, modifiers) {
            return task;
        }
        if let Some(task) = self.tab_menu_key(key, modifiers) {
            return task;
        }
        // The context menu: Up, Down, Home and End move the highlight, Enter and Space choose it.
        if let Some(task) = self.menu_key(key, modifiers) {
            return task;
        }
        // Any other key closes the open context menu (Escape only the menu); pure modifier keys do not.
        let is_modifier = matches!(
            key,
            Key::Named(Named::Shift | Named::Control | Named::Alt | Named::AltGraph | Named::Super)
        );
        // The keys that open the menu close it again.
        if !is_modifier
            && self.w.menu.take().is_some()
            && (matches!(key, Key::Named(Named::Escape))
                || self.key_action(key, modifiers, text) == Some(Action::ContextMenu))
        {
            return Task::none();
        }
        if !is_modifier
            && (self.w.profile_menu.take().is_some()
                || self.w.tab_menu.take().is_some()
                || self.present.menu.take().is_some())
        {
            return Task::none();
        }
        // The broadcast menu took the iced focus from the input line: the line gets it back.
        if !is_modifier && self.w.broadcast_menu.take().is_some() {
            return self.refocus_open_field().unwrap_or_else(Task::none);
        }
        // The name field of a tab: Enter keeps the name, Escape the old one.
        if let Some(task) = self.tab_rename_key(key) {
            return task;
        }
        let searching = self.focused().search.is_some();
        let renaming = self.focused().rename.is_some();
        if renaming {
            if let Some(task) = self.rename_key(key) {
                return task;
            }
        }
        if searching {
            if let Some(task) = self.search_key(key, modifiers) {
                return task;
            }
        }
        // The input editor's field takes the keys even when it lost the keyboard focus.
        if let Some(task) = self.editor_key(key, modifiers, text) {
            return task;
        }
        // A plugin view in the focused pane: its keys, only shortcuts pass, nothing reaches
        // a session.
        if let Some(task) = self.plugin_view_key(key, modifiers, text) {
            return task;
        }
        if let Some(task) = self.preview_key(key, modifiers, text) {
            return task;
        }
        // A paste while an input field is open is dropped in `Message::Paste`.
        // The shortcut of a command (a plugin's too: they are bindings of the keymap).
        if let Some((id, args)) = self.key_command(key, modifiers, text) {
            let word = Action::from_id(id.as_str()).filter(|a| a.shell_bytes().is_some());
            if let Some(action) = word {
                return self.type_word_key(action, key, modifiers, text, keypad, stroke);
            }
            // A plugin's shortcut works only while no input field is open.
            if !id.as_str().starts_with(keymap::PLUGIN_PREFIX) || self.open_field().is_none() {
                return self.run_key_command(&id, &args);
            }
        }
        // While an input field is open, nothing reaches the shell. If the field lost
        // the focus (a click on the title bar or a search button, another pane), the
        // key puts it back. Keys a field does not take (Ctrl+D, Tab, Up) end here too.
        if let Some(task) = self.refocus_open_field() {
            return task;
        }
        // A pane whose connection ended (or was not made yet) has no process for
        // the keys: R, Enter and Escape act on the connection, nothing else counts.
        let status = self.focused().status;
        if !status.is_running() {
            return self.connection_key(status, key, modifiers);
        }
        let pane = self.focused();
        let mode = pane.session.mode();
        // Application keypad mode (DECKPAM): keypad keys send their own sequences.
        let legacy = keypad
            .and_then(|last| keys::encode_keypad(last, modifiers, mode))
            .or_else(|| keys::encode(key, modifiers, text, mode));
        match stroke {
            Some(stroke) => self.write_key(legacy, stroke),
            None => legacy.map_or_else(Task::none, |bytes| self.write_input(bytes)),
        }
    }

    /// Changes the window's font size and adapts all panes in all tabs to the new cell size.
    fn zoom(&mut self, step: Zoom) {
        let current = self.metrics.font_size;
        let target = config::clamp_font_size(match step {
            Zoom::In => current + 1.0,
            Zoom::Out => current - 1.0,
            Zoom::Reset => DEFAULT_FONT_SIZE,
        });
        if target == current {
            return;
        }
        self.apply_font_size(target);
        // The zoom level is the saved font size.
        self.settings.appearance.font_size = target;
        self.save_settings();
        // Only the font size changed: other typed values (the interface size) stay.
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.font_size_changed();
        }
    }

    /// Adapts all panes in all tabs to the cell size of `size`.
    fn apply_font_size(&mut self, size: f32) {
        let old = self.metrics;
        self.metrics = self.fx.measure(size);
        let metrics = self.metrics;
        let fx = &self.fx;
        // Hidden tabs and other windows too: their drawing areas do not report a new size.
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                // A zoomed pane keeps its distance to the window's size.
                let before = pane.metrics(old);
                if pane.zoom != 0 {
                    (pane.zoom, pane.own_metrics) =
                        extras_app::pane_zoom_metrics(fx, metrics.font_size, i32::from(pane.zoom));
                }
                pane.apply_metrics(before, pane.metrics(metrics));
            }
        }
        // tmux panes keep tmux's sizes: tmux is told the room there is now.
        self.tmux_force_size();
        self.tmux_area_changed(self.w.active);
    }

    /// Makes the current settings take effect (language, font size, color scheme,
    /// shortcuts, terminal options). The single place for this: startup, the
    /// settings dialog and config reloads all end up here. Update checking follows
    /// `settings.general.check_updates` in `subscription()`.
    fn apply_settings(&mut self) {
        let language_before = i18n::language();
        apply_language(self.settings.general.language);
        if i18n::language() != language_before {
            self.plugins.language_changed(match i18n::language() {
                i18n::Lang::De => "de",
                i18n::Lang::En => "en",
            });
        }
        self.remote_devices_log_folder();
        self.sync_meter();
        self.sync_git_info();
        self.sync_history_file(true);
        logging::set_setting(self.settings.general.log_level);
        theme::dim::set_ui_scale(self.settings.appearance.ui_scale);
        accent::apply(&self.settings.appearance.accent);
        let size = self.settings.appearance.font_size;
        if size != self.metrics.font_size {
            self.apply_font_size(size);
        }
        // "Follow system" is detected when the scheme setting is applied and then followed in the
        // background (`scheme_watch`: the desktop portal's change signal, else a check every
        // `SYSTEM_RECHECK_INTERVAL`).
        let scheme = self.settings.appearance.scheme;
        if self.applied_scheme != Some(scheme) {
            self.applied_scheme = Some(scheme);
            match scheme.scheme() {
                Some(fixed) => self.apply_scheme(fixed),
                // Before the window is up the desktop is asked right here (bounded wait); later the
                // question goes to a background thread, and what was known (or what is shown) stays until it answers.
                None if !self.booted => {
                    let detected = colors::detect_system_scheme();
                    self.system_scheme = Some(detected);
                    self.apply_scheme(detected);
                }
                None => {
                    self.scheme_request = true;
                    // The desktop's scheme as last known; else the shown one if it is a Patina one
                    // (no flash), else Patina Dark.
                    let shown = colors::scheme();
                    let until_answered = self
                        .system_scheme
                        .or_else(|| {
                            (shown == colors::Scheme::PatinaDark
                                || shown == colors::Scheme::PatinaLight)
                                .then_some(shown)
                        })
                        .unwrap_or(colors::Scheme::PatinaDark);
                    self.apply_scheme(until_answered);
                }
            }
        }
        // A change between two see-through values shows at once (the canvases paint the alpha).
        let alpha = theme::surface::alpha();
        theme::surface::set_opacity(self.settings.appearance.background_opacity);
        if theme::surface::alpha() != alpha {
            self.clear_pane_caches();
        }
        // Rebuilding only for changed overrides keeps dismissed notices from coming back.
        if self.applied_keys.as_ref() != Some(&self.settings.keys) {
            let keys = self.settings.keys.clone();
            for notice in self.rebuild_keymap(&keys) {
                self.add_notice(notice);
            }
            self.applied_keys = Some(keys);
        }
        self.apply_terminal_settings();
        self.snippets_changed();
        self.reevaluate_live();
        self.apply_user_host();
        self.apply_log_highlight();
        self.apply_ioc_marks();
        self.sweep_recordings_if_due(Instant::now());
        // A profile may have got another scheme (its panes are drawn from a cache).
        self.note_system_scheme();
        self.clear_profile_pane_caches();
    }

    /// Open panes of a profile that was renamed (`old`: the list before) take the new name, so
    /// its scheme stays on them and a split starts the same profile. Shell, arguments, start
    /// directory and variables only apply to panes started afterwards.
    fn follow_profile_renames(&mut self, old: &[profiles::Profile]) -> bool {
        let renames = profiles::renames(old, &self.settings.profiles.list);
        if renames.is_empty() {
            return false;
        }
        // Saved layouts too (the settings dialog renamed them already; a hand edit did not).
        let mut layouts_changed = false;
        for (before, after) in &renames {
            layouts_changed |=
                layouts::rename_profile(&mut self.settings.layouts.list, before, after);
        }
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut() {
                if let Some((_, new)) = renames
                    .iter()
                    .find(|(before, _)| pane.profile.as_deref() == Some(before.as_str()))
                {
                    pane.profile = Some(new.clone());
                }
            }
        }
        layouts_changed
    }

    fn clear_profile_pane_caches(&self) {
        for tab in self.windows().flat_map(|win| &win.tabs) {
            for (_, pane) in tab.panes.iter() {
                if pane.profile.is_some() {
                    pane.cache.clear();
                }
            }
        }
    }

    /// Writes what changed against `old` to `config.toml` and `layouts.toml`. The start layout
    /// is named in the one and kept in the other, so renaming or deleting it changes both: if
    /// one of the two is not written, the other one is taken back, so they never disagree.
    fn save_config_and_layouts(&mut self, old: &config::Settings) {
        let start_moved = self.settings.layouts.start != old.layouts.start;
        let mut layouts_changed = self.settings.layouts.list != old.layouts.list;
        // The config file is only rewritten when something in it changed.
        if !same_config(&self.settings, old) {
            let written = self.save_settings();
            if written != FileSave::Written && start_moved && layouts_changed {
                // Reloaded: the file's start layout stays (a hand edit may have changed it).
                if written == FileSave::Failed {
                    self.settings.layouts.start = old.layouts.start.clone();
                }
                self.settings.layouts.list = old.layouts.list.clone();
                layouts_changed = false;
                self.dialog_reload();
            }
        }
        if !layouts_changed {
            return;
        }
        let written = self.save_layouts();
        if written != FileSave::Written && start_moved {
            if written == FileSave::Failed {
                self.settings.layouts.list = old.layouts.list.clone();
            }
            self.settings.layouts.start = old.layouts.start.clone();
            let _ = self.save_settings();
            self.dialog_reload();
        }
    }

    /// The settings page shows the settings as they are now.
    pub(crate) fn dialog_reload(&mut self) {
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.settings_reloaded(&self.settings);
        }
    }

    /// Writes the settings to disk; a failure becomes a notice.
    fn save_settings(&mut self) -> FileSave {
        let Some(path) = self.config_file.path.clone() else {
            return FileSave::Written;
        };
        if self.skip_save_if_edited(config::SavedFile::Config) {
            return FileSave::Reloaded;
        }
        // A file Patina could not fully take in is backed up first (see `config::save`).
        match config::save(&path, &self.settings, &mut self.config_file.backups) {
            Ok(saved) => {
                self.config_file.mark_saved();
                if let Some(notice) = saved.notice(config::SavedFile::Config) {
                    self.add_notice(notice);
                }
                FileSave::Written
            }
            Err(err) => {
                log::warn!("settings could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Config));
                FileSave::Failed
            }
        }
    }

    /// A hand edit of the file `which` that the poll has not seen yet (it looks every 2 s) must
    /// not be overwritten unseen: it is loaded now (true) and the user repeats the change. A
    /// file that is gone (no stamp) is simply written again.
    fn skip_save_if_edited(&mut self, which: config::SavedFile) -> bool {
        let file = match which {
            config::SavedFile::Config => &self.config_file,
            config::SavedFile::Snippets => &self.snippets_file,
            config::SavedFile::Layouts => &self.layouts_file,
            config::SavedFile::Rules => &self.rules_file,
            config::SavedFile::Tunnels => &self.tunnels_file,
            config::SavedFile::Workspaces => &self.workspaces_file,
        };
        if !file.edited_on_disk() {
            return false;
        }
        match which {
            config::SavedFile::Config => {
                log::info!("the config file changed on disk before a save; it is reloaded and the save is skipped");
                self.reload_settings();
                self.add_notice(tr("The config file was changed on disk and has been reloaded. Please repeat your change.").to_owned());
            }
            config::SavedFile::Snippets => {
                log::info!("the snippets file changed on disk before a save; it is reloaded and the save is skipped");
                self.reload_snippets();
                self.add_notice(tr("The snippets file was changed on disk and has been reloaded. Please repeat your change.").to_owned());
            }
            config::SavedFile::Layouts => {
                log::info!("the layouts file changed on disk before a save; it is reloaded and the save is skipped");
                self.reload_layouts();
                self.add_notice(tr("The layouts file was changed on disk and has been reloaded. Please repeat your change.").to_owned());
            }
            config::SavedFile::Rules => {
                log::info!("the rules file changed on disk before a save; it is reloaded and the save is skipped");
                self.reload_rules();
                self.add_notice(tr("The rules file was changed on disk and has been reloaded. Please repeat your change.").to_owned());
            }
            config::SavedFile::Tunnels => self.tunnels_edited_on_disk(),
            config::SavedFile::Workspaces => self.workspaces_edited_on_disk(),
        }
        true
    }

    /// Re-reads the color scheme files if the folder changed. A scheme that is in use and was edited
    /// takes its new colours; one that is gone gives way to Patina Dark (or the global scheme).
    fn reload_themes(&mut self) {
        let Some(dir) = self.themes_dir.take_change() else {
            return;
        };
        for notice in themefile::reload(Some(&dir)) {
            self.add_notice(notice);
        }
        self.refresh_scheme_settings();
    }

    /// Makes the settings' scheme handles the current versions (see `schemes::current_version`).
    /// A custom scheme that is gone (its file is broken, renamed or removed) stays configured under its id
    /// (shown as Patina Dark meanwhile), so saving settings does not lose it and it is back when the file is.
    fn refresh_scheme_settings(&mut self) {
        let mut gone: Vec<&'static str> = Vec::new();
        let mut changed = false;
        let appearance = self.settings.appearance.scheme;
        let (now, just_gone) = appearance.refreshed_keeping_id();
        if let (true, config::SchemeSetting::Named(scheme)) = (just_gone, appearance) {
            gone.push(scheme.name());
        }
        changed |= now != appearance;
        self.settings.appearance.scheme = now;
        for profile in &mut self.settings.profiles.list {
            let Some(setting) = profile.scheme else {
                continue;
            };
            let (now, just_gone) = setting.refreshed_keeping_id();
            if let (true, config::SchemeSetting::Named(scheme)) = (just_gone, setting) {
                gone.push(scheme.name());
            }
            changed |= now != setting;
            profile.scheme = Some(now);
        }
        gone.dedup();
        for name in gone {
            self.add_notice(i18n::fill(
                tr("The color scheme '{name}' is gone; Patina Dark or the global scheme is used."),
                &[("name", name)],
            ));
        }
        if changed {
            self.apply_settings();
            self.dialog_reload();
        }
    }

    /// Replaces the notices of the config file by `fresh`; notices of other sources stay.
    fn replace_config_notices(&mut self, fresh: Vec<String>) {
        let old = std::mem::take(&mut self.config_notices);
        self.notices.retain(|notice| !old.contains(notice));
        for notice in &fresh {
            self.add_notice(notice.clone());
        }
        self.config_notices = fresh;
    }

    /// Re-reads the config file if it was changed by someone else.
    fn reload_settings(&mut self) {
        let Some(path) = self.config_file.take_change() else {
            return;
        };
        match config::reload_from(&path, &self.settings) {
            // Deleted: the running settings stay until the next save recreates the file.
            config::Reload::Missing => {}
            config::Reload::Unusable(notice) => {
                log::warn!(
                    "the config file changed but cannot be used; keeping the current settings"
                );
                self.replace_config_notices(vec![notice]);
            }
            config::Reload::Loaded(report) => {
                if !report.notices.is_empty() {
                    log::warn!("{} problem(s) in the changed config file; the affected values use their defaults", report.notices.len());
                }
                self.replace_config_notices(report.notices);
                // The snippets, the rules and the saved layouts are not in this file: they stay
                // as they are.
                let snippets = std::mem::take(&mut self.settings.snippets);
                let rules = std::mem::take(&mut self.settings.rules);
                let tunnels = std::mem::take(&mut self.settings.tunnels);
                let workspaces = std::mem::take(&mut self.settings.workspaces);
                let layouts = std::mem::take(&mut self.settings.layouts.list);
                let old = std::mem::replace(&mut self.settings, report.settings);
                self.settings.snippets = snippets;
                self.settings.rules = rules;
                self.settings.tunnels = tunnels;
                self.settings.workspaces = workspaces;
                self.settings.layouts.list = layouts;
                // A value the file lost to a problem falls back to its default: the history
                // file then only stops being written (`apply_settings` changes nothing more).
                if !self.config_notices.is_empty() {
                    self.sync_history_file(false);
                }
                if self.follow_profile_renames(&old.profiles.list) {
                    let _ = self.save_layouts();
                }
                self.apply_settings();
                self.apply_extras(&old.extras, old.meter.clock);
                // As for the broadcast history: a value the file lost to a problem never
                // deletes the input history's file.
                let tidy = self.config_notices.is_empty();
                self.sync_editor_settings(&old.editor, tidy);
                self.dialog_reload();
            }
        }
    }

    /// Writes `snippets.toml`; a file that had content Patina could not keep is backed up
    /// first, a failure becomes a notice.
    fn save_snippets(&mut self) {
        let Some(path) = self.snippets_file.path.clone() else {
            return;
        };
        if self.skip_save_if_edited(config::SavedFile::Snippets) {
            return;
        }
        let omitted = snippets::serialize_capped(&self.settings.snippets).1;
        match snippets::save(
            &path,
            &self.settings.snippets,
            &mut self.snippets_file.backups,
        ) {
            Ok(saved) => {
                self.snippets_file.mark_saved();
                if omitted > 0 {
                    log::warn!("the snippets file is full: {omitted} snippet(s) were not written");
                    self.add_notice(i18n::count_text(
                        omitted,
                        "The snippets file is full: 1 snippet was not saved. Delete some large snippets.",
                        "The snippets file is full: {count} snippets were not saved. Delete some large snippets.",
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Snippets) {
                    self.add_notice(notice);
                }
            }
            Err(err) => {
                log::warn!("snippets could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Snippets));
            }
        }
    }

    /// Re-reads `snippets.toml` if it was changed by someone else (hand edits).
    fn reload_snippets(&mut self) {
        let Some(path) = self.snippets_file.take_change() else {
            return;
        };
        match snippets::reload_from(&path) {
            // Deleted: the running snippets stay until the next save recreates the file.
            snippets::Reload::Missing => {}
            snippets::Reload::Unusable(notice) => self.add_notice(notice),
            snippets::Reload::Loaded(loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                if loaded.snippets != self.settings.snippets {
                    self.settings.snippets = loaded.snippets;
                    self.snippets_changed();
                    self.dialog_reload();
                }
            }
        }
    }

    /// Writes `rules.toml`, like `save_snippets` does for the snippets.
    fn save_rules(&mut self) {
        let Some(path) = self.rules_file.path.clone() else {
            return;
        };
        if self.skip_save_if_edited(config::SavedFile::Rules) {
            return;
        }
        let omitted = rules::file::serialize_capped(&self.settings.rules).1;
        match rules::file::save(&path, &self.settings.rules, &mut self.rules_file.backups) {
            Ok(saved) => {
                self.rules_file.mark_saved();
                if omitted > 0 {
                    log::warn!("the rules file is full: {omitted} rule(s) were not written");
                    self.add_notice(i18n::count_text(
                        omitted,
                        "The rules file is full: 1 rule was not saved.",
                        "The rules file is full: {count} rules were not saved.",
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Rules) {
                    self.add_notice(notice);
                }
            }
            Err(err) => {
                log::warn!("rules could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Rules));
            }
        }
    }

    /// Re-reads `rules.toml` if it was changed by someone else (hand edits).
    fn reload_rules(&mut self) {
        let Some(path) = self.rules_file.take_change() else {
            return;
        };
        match rules::file::reload_from(&path) {
            // Deleted: the running rules stay until the next save recreates the file.
            rules::file::Reload::Missing => {}
            rules::file::Reload::Unusable(notice) => self.add_notice(notice),
            rules::file::Reload::Loaded(loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                if loaded.rules != self.settings.rules {
                    self.settings.rules = loaded.rules;
                    self.rules_rebuild();
                    self.dialog_reload();
                }
            }
        }
    }

    /// Writes `layouts.toml`, like `save_snippets` does for the snippets.
    fn save_layouts(&mut self) -> FileSave {
        let Some(path) = self.layouts_file.path.clone() else {
            return FileSave::Written;
        };
        if self.skip_save_if_edited(config::SavedFile::Layouts) {
            return FileSave::Reloaded;
        }
        match layouts::save(
            &path,
            &self.settings.layouts,
            &mut self.layouts_file.backups,
        ) {
            Ok((saved, omitted)) => {
                self.layouts_file.mark_saved();
                if omitted > 0 {
                    log::warn!("the layouts file is full: {omitted} layout(s) were not written");
                    self.add_notice(i18n::count_text(
                        omitted,
                        "The layouts file is full: 1 layout was not saved. Delete some large layouts.",
                        "The layouts file is full: {count} layouts were not saved. Delete some large layouts.",
                    ));
                }
                if let Some(notice) = saved.notice(config::SavedFile::Layouts) {
                    self.add_notice(notice);
                }
                FileSave::Written
            }
            Err(err) => {
                log::warn!("layouts could not be saved: {}", err.log_reason());
                self.add_notice(err.notice(config::SavedFile::Layouts));
                FileSave::Failed
            }
        }
    }

    /// Re-reads `layouts.toml` if it was changed by someone else (hand edits).
    fn reload_layouts(&mut self) {
        let Some(path) = self.layouts_file.take_change() else {
            return;
        };
        match layouts::reload_from(&path) {
            // Deleted: the running layouts stay until the next save recreates the file.
            layouts::Reload::Missing => {}
            layouts::Reload::Unusable(notice) => self.add_notice(notice),
            layouts::Reload::Loaded(mut loaded) => {
                if let Some(line) = &loaded.log {
                    log::warn!("{line}");
                }
                for notice in loaded.notices {
                    self.add_notice(notice);
                }
                // Layouts whose name stayed keep their tabs (and a name edit on the page).
                layouts::keep_ids(&self.settings.layouts.list, &mut loaded.list);
                if loaded.list != self.settings.layouts.list {
                    self.settings.layouts.list = loaded.list;
                    self.dialog_reload();
                }
            }
        }
    }

    /// The snippets changed (edited, reloaded): forgets values of snippets that are gone and
    /// closes a card whose snippet is gone or has other placeholders now.
    fn snippets_changed(&mut self) {
        let snippets = &self.settings.snippets;
        self.snippet_values
            .retain(|name, _| snippets.get(name).is_some());
        for win in all_windows_mut(&mut self.w, &mut self.parked) {
            let changed = win.snippet_card.as_ref().is_some_and(|card| {
                snippets
                    .get(&card.snippet.name)
                    .is_none_or(|snippet| *snippet != card.snippet)
            });
            if changed {
                win.snippet_card = None;
            }
        }
        self.editor_snippets_changed();
    }

    fn add_notice(&mut self, text: String) {
        if self.notices.len() < MAX_NOTICES && !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }

    /// Opens the search bar in the focused pane (or puts the focus back into the input field).
    fn open_search(&mut self) -> Task<Message> {
        // A plugin view has no terminal to search in.
        if self.focused().is_content_only() {
            return Task::none();
        }
        self.w.input_line_focused = false;
        // Only one input field at a time.
        self.finish_tab_rename(true);
        if self.focused().rename.is_some() {
            self.cancel_rename(self.focused().id);
        }
        let pane = self.focused_mut();
        let search = pane.search.get_or_insert_with(|| {
            SearchState::new(pane.session.term.lock().grid().display_offset())
        });
        iced::widget::operation::focus(search.id.clone())
    }

    /// Keys of the search bar; `None` if the key does not belong to it.
    fn search_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let id = self.focused().id;
        let msg = match key {
            Key::Named(Named::Escape) => SearchMsg::Close,
            Key::Named(Named::Enter) if modifiers.shift() => SearchMsg::Prev,
            Key::Named(Named::Enter) => SearchMsg::Next,
            Key::Character(c)
                if modifiers.alt()
                    && !modifiers.control()
                    && !modifiers.shift()
                    && c.eq_ignore_ascii_case("c") =>
            {
                SearchMsg::ToggleCase
            }
            _ => return None,
        };
        Some(self.update_search(id, msg))
    }

    fn update_search(&mut self, id: PaneId, msg: SearchMsg) -> Task<Message> {
        // The input field first enters Alt+C as the character "c"; that does not count as input.
        let alt_held = self.modifiers.alt();
        if matches!(msg, SearchMsg::Input(_)) {
            self.w.input_line_focused = false;
        }
        let Some(pane) = self.pane_mut(id) else {
            return Task::none();
        };
        let Some(search) = &mut pane.search else {
            return Task::none();
        };
        let mut term = pane.session.term.lock();
        match msg {
            SearchMsg::Input(query) => {
                if !alt_held {
                    search.set_query(&query, &mut term);
                }
            }
            SearchMsg::Next => search.step(true, &mut term),
            SearchMsg::Prev => search.step(false, &mut term),
            SearchMsg::ToggleCase => search.toggle_case(&mut term),
            SearchMsg::Close => {
                search.restore_position(&mut term);
                drop(term);
                pane.search = None;
            }
        }
        pane.cache.clear();
        Task::none()
    }

    /// Opens the inline rename input in the focused pane (or puts the focus back into it).
    fn open_rename(&mut self) -> Task<Message> {
        // A plugin view has no name row (its header shows the view's title).
        if self.focused().is_content_only() {
            return Task::none();
        }
        self.w.input_line_focused = false;
        self.finish_tab_rename(true);
        let id = self.focused().id;
        if self.focused().search.is_some() {
            let _ = self.update_search(id, SearchMsg::Close);
        }
        let metrics = self.metrics;
        let maximised = self.tab().panes.maximized() == Some(self.tab().focus());
        self.focused_mut().change_strip(maximised, metrics, |pane| {
            let rename = pane
                .rename
                .get_or_insert_with(|| RenameState::new(pane.name.as_deref()));
            iced::widget::operation::focus(rename.id.clone())
        })
    }

    /// Keys of the rename input; `None` if the key does not belong to it.
    fn rename_key(&mut self, key: &Key) -> Option<Task<Message>> {
        let msg = match key {
            Key::Named(Named::Escape) => RenameMsg::Cancel,
            Key::Named(Named::Enter) => RenameMsg::Commit,
            _ => return None,
        };
        let id = self.focused().id;
        Some(self.update_rename(id, msg))
    }

    fn update_rename(&mut self, id: PaneId, msg: RenameMsg) -> Task<Message> {
        match msg {
            RenameMsg::Input(value) => {
                self.w.input_line_focused = false;
                if let Some(rename) = self.pane_mut(id).and_then(|p| p.rename.as_mut()) {
                    // Control characters never enter the field; the length is bounded.
                    rename.value = value
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(panename::MAX_NAME_CHARS)
                        .collect();
                }
            }
            RenameMsg::Commit => self.finish_rename(id, true),
            RenameMsg::Cancel => self.cancel_rename(id),
        }
        Task::none()
    }

    fn cancel_rename(&mut self, id: PaneId) {
        self.finish_rename(id, false);
    }

    /// Closes the rename input of a pane; with `apply` its text becomes the name
    /// (empty text clears the name).
    fn finish_rename(&mut self, id: PaneId, apply: bool) {
        let metrics = self.metrics;
        let maximised = self
            .locate(id)
            .is_some_and(|(index, handle)| self.w.tabs[index].panes.maximized() == Some(handle));
        let Some(pane) = self.pane_mut(id) else {
            return;
        };
        let had_strip = pane.has_strip(maximised);
        let Some(rename) = pane.rename.take() else {
            return;
        };
        if apply {
            pane.name = panename::sanitize_name(&rename.value);
            pane.session
                .recording_context(modules::case::evidence::Context {
                    pane: pane.name.clone(),
                    ..modules::case::evidence::Context::default()
                });
        }
        pane.strip_changed(had_strip, maximised, metrics);
    }

    /// The rename input only lives in the focused pane of the visible tab; it is applied
    /// as soon as the focus moves elsewhere (click in another pane, tab switch).
    fn commit_stale_renames(&mut self) {
        let focused = self.focused().id;
        let stale: Vec<PaneId> = self
            .w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter())
            .filter(|(_, pane)| pane.rename.is_some() && pane.id != focused)
            .map(|(_, pane)| pane.id)
            .collect();
        for id in stale {
            self.finish_rename(id, true);
        }
    }

    fn update_view(&mut self, id: PaneId, event: ViewEvent) -> Task<Message> {
        let Some((index, handle)) = self.locate(id) else {
            return Task::none();
        };
        // In click mode a click chooses the pane: nothing of the mouse reaches it.
        if self.pick_click.is_some() && !matches!(event, ViewEvent::Resized(_)) {
            return Task::none();
        }
        match event {
            ViewEvent::PointerEntered => {
                self.w.dnd.pointer = Some(id);
                self.pointer_entered(id);
                return Task::none();
            }
            ViewEvent::Zoom(steps) => {
                self.zoom_pane(id, steps);
                return Task::none();
            }
            // Without the module there is no header and no block menu: nothing to hover or click.
            ViewEvent::BlockHover(_) | ViewEvent::BlockMenu { .. }
                if !self.modules.is_enabled(modules::blocks::ID) =>
            {
                return Task::none();
            }
            ViewEvent::BlockHover(block) => {
                self.block_hovered(id, block);
                return Task::none();
            }
            ViewEvent::PluginMark(mark) => {
                self.w.plugin_card = mark.clone().map(|mark| (id, mark));
                return self.plugin_hover_wanted(id, mark.as_ref());
            }
            ViewEvent::CopyMatch(text) => {
                let end = self.update_view(id, ViewEvent::Select(Selecting::End));
                return Task::batch([end, self.copy_log_match(text)]);
            }
            ViewEvent::Select(Selecting::Start { .. }) => self.w.selecting = true,
            ViewEvent::Select(Selecting::Edge {
                lines,
                column,
                side,
            }) => {
                self.w.select_scroll = (lines != 0).then_some((id, lines, column, side));
                if lines != 0 {
                    self.select_scroll_step();
                }
                return Task::none();
            }
            ViewEvent::Select(Selecting::End) => {
                self.w.selecting = false;
                self.w.select_scroll = None;
            }
            _ => {}
        }
        // A click, middle click or right click in a pane gives it the focus.
        if index == self.w.active
            && matches!(
                event,
                ViewEvent::Select(Selecting::Start { .. })
                    | ViewEvent::PastePrimary
                    | ViewEvent::PasteClipboard
                    | ViewEvent::ContextMenu { .. }
                    | ViewEvent::BlockMenu { .. }
                    | ViewEvent::OpenLink(_)
                    | ViewEvent::OpenHyperlink { .. }
                    | ViewEvent::OpenHost(_)
                    | ViewEvent::Press(_)
            )
        {
            self.set_focus(handle);
            self.w.input_line_focused = false;
            self.w.sidebar.focused = false;
        }
        let metrics = self.metrics;
        let copy_on_select = self.copy_on_select();
        let strip = self.strip_prompts();
        let copy_extras = self.menu_copy_extras();
        let viewer =
            matches!(event, ViewEvent::ContextMenu { .. }) && self.view_env.viewer_name().is_some();
        let Some(pane) = self.w.tabs[index].panes.get_mut(handle) else {
            return Task::none();
        };
        match event {
            ViewEvent::Resized(size) => {
                pane.area = size;
                pane.fit_grid(pane.metrics(metrics));
                pane.cache.clear();
                // tmux sizes a tmux pane: it is told the room there is.
                if pane.tmux.is_some() {
                    self.tmux_area_changed(index);
                }
            }
            ViewEvent::Scroll(lines) => {
                pane.session.scroll(lines);
                pane.cache.clear();
            }
            // Mouse reports; an ended connection has no process to get them.
            ViewEvent::Write(bytes) if pane.status.is_running() => pane.session.write(bytes),
            ViewEvent::Write(_) => {}
            // A click for a program: the pane got the focus above and the click goes to
            // this pane only, never to a broadcast. Like any click it applies a new name.
            ViewEvent::Press(bytes) => {
                if pane.status.is_running() && !bytes.is_empty() {
                    pane.session.write(bytes);
                }
                if pane.rename.is_some() {
                    self.finish_rename(id, true);
                }
            }
            ViewEvent::Select(step) => match step {
                Selecting::Start { kind, point, side } => {
                    pane.session.start_selection(kind, point, side);
                    pane.clear_block_selection();
                    pane.cache.clear();
                    // A click on the terminal applies the new name.
                    if pane.rename.is_some() {
                        self.finish_rename(id, true);
                        return Task::none();
                    }
                    // Input keeps going to the search bar, not to the shell.
                    if let Some(search) = &pane.search {
                        return iced::widget::operation::focus(search.id.clone());
                    }
                }
                Selecting::Update { point, side } => {
                    pane.session.update_selection(point, side);
                    pane.cache.clear();
                }
                // Handled above: the timer scrolls.
                Selecting::Edge { .. } => {}
                Selecting::End => match pane.session.copy_text(strip) {
                    // Selected text lands in the primary selection as usual. Blank cells only
                    // replace nothing there (as "Copy" is greyed out for them).
                    Some(text) if !text.trim().is_empty() => {
                        return self.copy_to_selection(text, copy_on_select)
                    }
                    Some(_) => {}
                    // Plain click without dragging: clear the selection.
                    None => {
                        pane.session.clear_selection();
                        pane.cache.clear();
                    }
                },
            },
            ViewEvent::PastePrimary => return iced::clipboard::read_primary().map(Message::Paste),
            // The same way as Ctrl+Shift+V: blocked states, the live-host guard, confirmations.
            ViewEvent::PasteClipboard => return iced::clipboard::read().map(Message::Paste),
            // A plain URL is its own text: user information and internationalised hosts ask.
            ViewEvent::OpenLink(url) => {
                let local = pane.shows_local_folder();
                self.open_hyperlink(&url, &url, &url, false, local)
            }
            ViewEvent::OpenHyperlink {
                uri,
                text,
                word,
                cut,
            } => {
                let local = pane.shows_local_folder();
                self.open_hyperlink(&text, &word, &uri, cut, local)
            }
            ViewEvent::OpenHost(target) => return self.open_host_link(&target),
            ViewEvent::ContextMenu { position, block } => {
                let block = block.map(|block| menu::BlockRef { pane: id, block });
                let click = Some((position, pane.metrics(metrics).height));
                let scrollback = modules::blocks::app::scrollback_entries(pane, viewer, click);
                let mut state = Self::pane_menu(pane, position, block, copy_extras, scrollback);
                let link = linkmenu::at_click(pane, position, pane.metrics(metrics));
                // The fields, not `App::ioc_marks_on`: the pane is borrowed from the window.
                let marks_on =
                    self.settings.terminal.mark_iocs && self.modules.is_enabled(modules::soc::ID);
                let mark = marks_on.then(|| {
                    modules::soc::ioc_marks_app::at_click(
                        &self.ioc_marks.marker,
                        pane,
                        position,
                        pane.metrics(metrics),
                    )
                });
                let mark = mark.flatten();
                state.link = link.as_ref().map(|_| id);
                self.w.link_menu = link;
                state.ioc_mark = mark.as_ref().map(|_| id);
                self.w.ioc_mark_menu = mark;
                self.finish_menu(id, &mut state);
                self.w.menu = Some(state);
                self.w.profile_menu = None;
                self.w.menu_highlight = None;
            }
            // A click on the exit marker of a command block: a menu with its entries only.
            ViewEvent::BlockMenu { block, position } => {
                // The block becomes the selected one.
                if pane.blocks.selected != Some(block) {
                    pane.blocks.selected = Some(block);
                    pane.cache.clear();
                }
                let rerun = pane.rerun_command(block).is_ok();
                let block_output = pane.session.block_has_output(block);
                let block = Some(menu::BlockRef { pane: id, block });
                let mut state = menu::State {
                    block,
                    block_only: true,
                    copy_extras: copy_extras.map(|copy| (id, copy)),
                    rerun,
                    block_output,
                    ..menu::State::at(position)
                };
                self.finish_menu(id, &mut state);
                // Nothing left in it (all hidden or left out): no menu, the block stays selected.
                self.w.menu = (!menu::choices(&state, &self.keymap).is_empty()).then_some(state);
                self.w.profile_menu = None;
                self.w.menu_highlight = None;
            }
            // Handled above.
            ViewEvent::PointerEntered
            | ViewEvent::Zoom(_)
            | ViewEvent::BlockHover(_)
            | ViewEvent::PluginMark(_)
            | ViewEvent::CopyMatch(_) => {}
        }
        Task::none()
    }

    /// The view of the window the app acts on (tests).
    #[cfg(test)]
    fn view(&self) -> Element<'_, Message> {
        focus::set_window(self.w.key.0);
        self.render(&self.w)
    }

    /// What the window `win` shows.
    fn render<'a>(&'a self, win: &'a Win) -> Element<'a, Message> {
        self.present_view_begin();
        if let Some(custom) = &win.customize {
            return self.customize_render(win, custom);
        }
        let tab = win.tab();
        let connect_all = tab.group.is_some()
            || tab
                .panes
                .iter()
                .filter(|(_, pane)| {
                    pane.status == connection::Status::Disconnected && !pane.is_content_only()
                })
                .count()
                > 1;
        let now = Instant::now();
        let several = tab.panes.len() > 1;
        let dragged = win
            .pane_drag
            .filter(|drag| drag.is_active() && drag.tab == tab.id);
        let dragged_name = dragged
            .and_then(|drag| win.pane_by_id(drag.pane))
            .map(|pane| pane.name.clone().unwrap_or_else(|| pane.title.clone()))
            .map(|label| self.present_text(label));
        let show_user_host = self.settings.terminal.highlight_user_host;
        let ctx = PaneCtx {
            several,
            connect_all,
            now,
            dragged,
            dragged_name,
            show_user_host,
        };
        // The tree of the page drawn by the shell widgets; a zoomed pane fills the area alone.
        let leaf_ctx = ctx;
        let views = shell::tree::Views {
            t: *tokens_iced::tokens(),
            sink: std::rc::Rc::new(Message::Shell),
            leaf: std::rc::Rc::new(move |leaf| {
                let zoomed = tab.panes.maximized().is_some();
                match tab.panes.get(leaf.id.0) {
                    Some(pane) => self.pane_content(win, tab, &leaf_ctx, leaf.id.0, pane, zoomed),
                    None => Space::new().width(Length::Fill).height(Length::Fill).into(),
                }
            }),
            tab: std::rc::Rc::new(|node| shell::stack::TabSpec::new(self.stack_title(tab, node))),
            min_size: min_pane_size(),
        };
        let grid: Element<'_, Message> = match tab.panes.maximized().and_then(|id| {
            tab.panes
                .layout()
                .leaves()
                .into_iter()
                .find(|l| l.id.0 == id)
        }) {
            Some(zoomed) => (views.leaf)(zoomed),
            None => shell::tree::node_view(&views, tab.panes.layout(), &[]),
        };
        // No `keyed::Column` here: iced diffs its child without checking the widget type and
        // keeps the tree on a key change, so a tab whose page is a split after one whose page
        // is a stack panics ("Downcast on stateless state"). A container diffs type-safe; the
        // terminal view tracks its pane and size itself (`ViewState::track`).
        let grid = container(grid).width(Length::Fill).height(Length::Fill);
        // The panes float on the window colour with a gap to the window edge (design 1);
        // banners and bars span the full width, so the gap belongs to the grid alone.
        let gap = theme::dim::pane_gap();
        let grid: Element<'_, Message> = container(grid)
            .padding(Padding {
                top: 0.0,
                right: gap,
                bottom: gap,
                left: gap,
            })
            .into();
        // See-through panes: the window is cleared to nothing, so the gaps get their paint
        // from a canvas behind the grid with a hole for each pane.
        let grid: Element<'_, Message> = if theme::surface::see_through() {
            let gaps = panegap::Gaps {
                page: tab.panes.page().clone(),
                padding: [gap, 0.0, gap, gap],
            };
            let gaps = Canvas::new(gaps).width(Length::Fill).height(Length::Fill);
            stack![gaps, grid]
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        } else {
            grid
        };
        // The members of the visible tab's broadcast, walked once for the input line and the
        // header bar.
        let members: Option<Vec<&Pane>> = tab.ring().map(|ring| self.ring_members(ring).collect());
        // The input line, or click mode's bar in its place.
        let bar: Option<Element<'_, Message>> = match &self.pick_click {
            Some(clicks) => Some(
                Element::from(crate::modules::broadcast::pick::click_bar(
                    self.click_count(clicks),
                ))
                .map(Message::BroadcastPick),
            ),
            None => tab
                .input_line
                .as_ref()
                .filter(|_| tab.broadcasting())
                .map(|line| {
                    let (targets, live) =
                        self.input_line_counts(members.as_deref().unwrap_or_default());
                    let status = self.compare.status(tab.ring());
                    let total = members.as_deref().map_or(0, <[_]>::len);
                    Element::from(crate::modules::broadcast::ring::input_bar(
                        line, targets, total, live, status,
                    ))
                    .map(Message::Broadcast)
                }),
        };
        let grid: Element<'_, Message> = match bar {
            Some(bar) => {
                // The bar keeps the same gap to the window edge below it.
                let bar = container(bar).padding(Padding {
                    top: 0.0,
                    right: gap,
                    bottom: gap,
                    left: gap,
                });
                column![grid, on_window(bar)].into()
            }
            None => grid,
        };
        let grid: Element<'_, Message> = match self.sidebar_view(win, bars_store::Side::Left) {
            Some(sidebar) => iced::widget::row![sidebar, grid].into(),
            None => grid,
        };
        let grid: Element<'_, Message> = match self.sidebar_view(win, bars_store::Side::Right) {
            Some(sidebar) => iced::widget::row![grid, sidebar].into(),
            None => grid,
        };
        // The bars' buttons register for the keyboard focus from the top down.
        let (notices, crash, recovery, update) = focus::scoped(
            focus::Scope::Bars,
            win.bar_focus.as_ref().and_then(focus::Ring::shown),
            || {
                (
                    self.notice_bar(),
                    self.crash_banner(),
                    self.recovery_banner(),
                    self.update_banner(),
                )
            },
        );
        // The status bar at the bottom of the window.
        let grid: Element<'_, Message> = match self.status_bar(win) {
            Some(status) => column![grid, on_window(status)].into(),
            None => grid,
        };
        let body: Element<'_, Message> = match update {
            Some(banner) => column![on_window(banner), grid].into(),
            None => grid,
        };
        let body: Element<'_, Message> = match recovery {
            Some(banner) => column![on_window(banner), body].into(),
            None => body,
        };
        let body: Element<'_, Message> = match crash {
            Some(banner) => column![on_window(banner), body].into(),
            None => body,
        };
        let body: Element<'_, Message> = match notices {
            Some(notices) => column![on_window(notices), body].into(),
            None => body,
        };
        let labels = self.tab_labels(win, now);
        let broadcast = members.as_ref().map(|members| titlebar::BroadcastInfo {
            // The panes the next input reaches, as the input line counts them.
            targets: members
                .iter()
                .filter(|pane| !pane.broadcast_excluded && pane.status.is_running())
                .count(),
            total: members.len(),
        });
        let top_order = self.top_entries(win);
        let placed = |entry: titlebar::TopEntry| top_order.contains(&entry);
        let bar = titlebar::view(
            &Bar {
                window: win.key.0,
                tabs: &labels,
                active: tab.id,
                hovered: win.hovered_tab,
                dragging: win.tab_drag.map(|drag| drag.tab),
                window_width: win.window_width,
                maximized: win.maximized,
                broadcast,
                search_open: win.focused().search.is_some(),
                rename: win
                    .tab_rename
                    .as_ref()
                    .map(|(tab, rename)| titlebar::TabRename {
                        tab: *tab,
                        id: &rename.id,
                        value: &rename.value,
                    }),
                keymap: &self.keymap,
                meter: self
                    .bar_meter(win)
                    .filter(|_| placed(titlebar::TopEntry::Meter)),
                items: &win.plugin_top,
                trees: &self.plugins.trees,
                strip_offset: win.tab_scroll,
                automatic: self
                    .automatic_pill()
                    .filter(|_| placed(titlebar::TopEntry::Automatic)),
                tunnels: self
                    .tunnel_pill()
                    .filter(|_| placed(titlebar::TopEntry::Tunnels)),
                presenting: self.present.on,
                clock: &self.clock_text(),
                order: &top_order,
            },
            &self.logo,
        )
        .map(Message::Title);
        let edges = titlebar::resize_edges(!win.maximized).map(Message::Title);
        let mut layers: Vec<Element<'_, Message>> =
            vec![column![on_window(bar), body].into(), edges];
        layers.extend(self.overlay_layers(win, now));
        stack(layers).into()
    }

    /// The content of one pane in `render`'s grid: terminal, header row, connection bar, frame
    /// and the overlays on top (search bar, drop target, click mode).
    fn pane_content<'a>(
        &'a self,
        win: &'a Win,
        tab: &'a Tab,
        ctx: &PaneCtx,
        handle: PaneId,
        pane: &'a Pane,
        maximized: bool,
    ) -> Element<'a, Message> {
        let focused = handle == tab.focus();
        // A pane of a kind this build does not draw: a placeholder.
        if let Some(foreign) = pane.foreign.as_ref() {
            let content = self.foreign_content(ctx, pane, foreign, focused);
            return self.with_drop_overlay(ctx, pane, content);
        }
        // A plugin view: no terminal, nothing of a terminal's around it.
        if let Some(open) = pane.plugin_view.as_deref().filter(|open| !open.terminal) {
            let content = self.plugin_view_content(tab, ctx, pane, open, focused);
            return self.with_drop_overlay(ctx, pane, content);
        }
        let metrics = pane.metrics(self.metrics);
        // A profile with its own scheme paints its pane's text area (and the pane's surface) in it.
        let scheme = self.pane_scheme(pane);
        let terminal = TerminalView {
            pane: pane.id,
            term: &pane.session.term,
            cache: &pane.cache,
            metrics,
            focused,
            // A window without the keyboard focus draws its cursor steady.
            cursor_visible: self.fx.blink.is_on() || !win.focused,
            highlight: pane
                .search
                .as_ref()
                .map_or(search::Highlight::NONE, SearchState::highlight),
            excluded: pane.ring.is_some() && pane.broadcast_excluded,
            running: pane.status.is_running(),
            blocks: pane.session.blocks(),
            images: pane.session.images(),
            bookmarks: Some(&pane.bookmarks),
            palette: scheme.map_or_else(colors::palette, colors::palette_of),
            prompt: ctx.show_user_host.then_some(&pane.prompt),
            live_pattern: &self.settings.broadcast.live_pattern,
            live: pane.live,
            origin: &pane.origin,
            putty: self.settings.extras.putty_mode,
            host_links: self.settings.extras.ctrl_click_hosts,
            link_modifier: self.settings.terminal.link_modifier,
            dim: extras_app::pane_dim(&self.settings.extras, ctx.several, focused),
            stamps: self.block_stamps(),
            flash: extras_app::flashing(pane, ctx.now),
            follow_focus: self.settings.extras.focus_follows_mouse,
            pane_zoom: self.settings.extras.pane_zoom,
            selected_block: pane.blocks.selected,
            ligatures: self.settings.appearance.ligatures,
            loghl: self.log_highlighter(pane),
            ioc_marks: self.ioc_marker(pane),
            plugin_marks: self.plugin_pane_marks(pane),
            present: self.present_masker(),
            time_hover: self.settings.terminal.time_hover,
        };
        let id = pane.id;
        let canvas = Element::from(
            Canvas::new(terminal)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .map(move |event| Message::View(id, event));
        let canvas = if self.modules.is_enabled(modules::blocks::ID) {
            modules::blocks::app::with_header(canvas, pane, metrics, self.settings.meter.clock)
        } else {
            canvas
        };
        let canvas = self.ai_indicator(id, canvas);
        let canvas = self.share_bar(id, canvas);
        // The header row (pills, name) only exists with a name, a live mark, a
        // broadcast or while renaming; the canvas shrinks by it.
        let canvas: Element<'_, Message> = if pane.has_strip(maximized) {
            let header_order = self.header_order();
            let broadcast = pane.ring.is_some().then(|| {
                let badge = Element::from(crate::modules::broadcast::ring::badge(
                    id,
                    pane.broadcast_excluded,
                ))
                .map(Message::Broadcast);
                // A pane whose output differed in the last comparison says so beside it.
                match self.compare_mark(id) {
                    Some(mark) => iced::widget::row![badge, mark]
                        .spacing(theme::dim::space_xs())
                        .align_y(iced::Alignment::Center)
                        .into(),
                    None => badge,
                }
            });
            let strip = panename::strip(
                panename::Strip {
                    name: pane.name.as_deref(),
                    rename: pane.rename.as_ref(),
                    live: pane.live,
                    focused,
                    broadcast,
                    recording: pane
                        .session
                        .is_recording()
                        .then_some(Message::RecordingStop(id)),
                    maximised: maximized.then_some(Message::PaneRestore),
                    // Only a pane of a tab with others can be moved, and not while one is maximised.
                    drag: (ctx.several && tab.panes.maximized().is_none())
                        .then_some(Message::PaneDragPress(id)),
                    user_host: pane
                        .prompt
                        .header(&self.settings.broadcast.live_pattern, pane.live)
                        .filter(|_| ctx.show_user_host)
                        .map(|(label, kind)| (self.present_text(label), kind)),
                    copy_host: Some(Message::CopyPromptHost(id)),
                    note: pane.note.as_deref(),
                    shared: pane.shared && pane.status.is_running(),
                    unencrypted: pane
                        .launch
                        .as_ref()
                        .is_some_and(|l| l.connect.unencrypted()),
                    git: pane.git_info().map(git_app::header),
                    vpn: pane.vpn.as_ref().map(vpn_app::header),
                    badges: self.checks_badge(id, &pane.checks),
                    order: header_order,
                    extra: self.bar_row(patina_docks::Bar::PaneHeader, win, Some(pane), true),
                },
                move |msg| Message::Rename(id, msg),
            );
            column![strip, canvas]
                .spacing(theme::dim::pane_strip_gap())
                .into()
        } else {
            canvas
        };
        // The host info card over the top of the terminal while it is open.
        let canvas: Element<'_, Message> = if pane.info.is_empty() {
            canvas
        } else {
            iced::widget::stack![canvas, host_info_app::card(id, &pane.info)].into()
        };
        // The connection checks' card while it is open.
        let canvas: Element<'_, Message> = match modules::checks::app::card(id, &pane.checks) {
            Some(card) => iced::widget::stack![canvas, card].into(),
            None => canvas,
        };
        // The input editor's list of suggestions over the terminal, right above its bar.
        let canvas: Element<'_, Message> = match editor_app::list_overlay(pane, metrics) {
            Some(list) => iced::widget::stack![
                canvas,
                container(list)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_y(iced::alignment::Vertical::Bottom)
            ]
            .into(),
            None => canvas,
        };
        // The input editor below the terminal (the terminal gives it the room).
        let canvas: Element<'_, Message> =
            match editor_app::bar(pane, metrics, &self.keymap, focused, self.editor_free(win)) {
                Some(bar) => column![canvas, bar].spacing(theme::dim::space_s()).into(),
                None => canvas,
            };
        // An ended or disconnected connection: its bar below the terminal.
        // The bar sits in the canvas's padded container: as wide as the grid.
        let size = pane.session.window_size();
        let bar_width = f32::from(size.num_cols) * f32::from(size.cell_width);
        let bar = pane
            .launch
            .as_ref()
            .and_then(|launch| {
                connection::bar(
                    id,
                    pane.status,
                    &self.present_text(launch.bar_title()),
                    ctx.connect_all,
                    bar_width,
                )
            })
            .or_else(|| {
                // An ended tmux connection: Reconnect attaches again.
                let tmux = pane.tmux?;
                connection::bar(
                    id,
                    pane.status,
                    &self.present_text(self.tmux_title(tmux.link)),
                    false,
                    bar_width,
                )
            })
            .or_else(|| {
                // A running connection the network went away under.
                let cause = pane
                    .net_warning
                    .as_ref()
                    .filter(|_| pane.status.is_running())?;
                Some(connection::warning_bar(
                    id,
                    &cause.text(&self.settings.meter.vpn_names),
                    bar_width,
                ))
            });
        let canvas: Element<'_, Message> = match bar {
            Some(bar) => column![canvas, bar.map(Message::Connection)]
                .spacing(theme::dim::space_s())
                .into(),
            None => canvas,
        };
        // The console of an SSH tunnel: what the tunnel does, with its buttons.
        let tunnel = pane
            .tunnel
            .as_deref()
            .and_then(|name| Some((name, &self.tunnels.get(name)?.phase)));
        let canvas: Element<'_, Message> = match tunnel {
            Some((name, phase)) => column![
                canvas,
                tunnel_list::pane_bar(
                    name,
                    phase,
                    self.settings.tunnels.get(name).is_none(),
                    bar_width
                )
                .map(Message::Tunnel)
            ]
            .spacing(theme::dim::space_s())
            .into(),
            None => canvas,
        };
        // A watch (watch mode): its bar below the terminal.
        let canvas = self.with_watch_bar(canvas, id, bar_width, ctx.now);
        // A saved password for the prompt of the focused pane: its offer below the terminal.
        let canvas = self.with_password_bar(canvas, id, bar_width, focused);
        // After a restart: the offer to resume the coding agent that ran here.
        let canvas = self.with_agent_bar(canvas, pane, bar_width);
        // The items plugins put in the head and the foot of a pane.
        let canvas = self.with_pane_bars(win, pane, canvas, pane.has_strip(maximized));
        // A plugin pane with a terminal: the plugin's tree above it.
        let canvas = self.with_plugin_tree(canvas, pane);
        // The rounded pane: its padding keeps text away from the corners and the
        // canvas out of the dividers' grab zones (see divider.rs). The border
        // and glow show the state: focused (verdigris), broadcasting (copper),
        // left out of a broadcast (dimmed). A lone pane has no focus frame.
        let kind = if pane.ring.is_some() {
            if pane.broadcast_excluded {
                PaneKind::Excluded
            } else if focused && ctx.several {
                PaneKind::BroadcastFocused
            } else {
                PaneKind::Broadcast
            }
        } else if focused && ctx.several {
            PaneKind::Active
        } else {
            PaneKind::Normal
        };
        let body = container(canvas)
            .padding(Padding {
                top: pane_padding_y(),
                bottom: pane_padding_y(),
                left: pane_padding_x(),
                right: pane_padding_x(),
            })
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::pane_style_in(kind, scheme));
        let body: Element<'_, Message> = body.into();
        let content: Element<'_, Message> = match &pane.search {
            Some(search) => {
                let bar = Element::from(search::bar(
                    search,
                    win.anims.value(anim::Key::Search(id), ctx.now, 1.0),
                ))
                .map(move |msg| Message::Search(id, msg));
                let overlay = container(bar)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(Padding {
                        top: theme::dim::scaled(10.0),
                        right: theme::dim::space_l(),
                        bottom: 0.0,
                        left: 0.0,
                    })
                    .align_x(iced::alignment::Horizontal::Right)
                    .align_y(iced::alignment::Vertical::Top);
                stack![body, overlay].into()
            }
            None => body,
        };
        let content = self.with_drop_overlay(ctx, pane, content);
        let content = self.with_plugin_card(id, content);
        // Click mode of the broadcast selection: the click chooses the pane.
        let content: Element<'_, Message> = match &self.pick_click {
            Some(clicks) => {
                let chosen = clicks.chosen.contains(&id);
                let overlay =
                    Element::from(crate::modules::broadcast::pick::click_overlay(id, chosen))
                        .map(Message::BroadcastPick);
                stack![content, overlay].into()
            }
            None => content,
        };
        content
    }

    /// `content` with the drop zones over it while a pane is moved by its name.
    fn with_drop_overlay<'a>(
        &self,
        ctx: &PaneCtx,
        pane: &Pane,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        match &ctx.dragged_name {
            Some(label) => {
                let overlay = panedrag::Overlay {
                    pane: pane.id,
                    source: ctx.dragged.is_some_and(|drag| drag.pane == pane.id),
                    label: label.clone(),
                };
                let overlay = Element::from(
                    Canvas::new(overlay)
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .map(Message::PaneDrop);
                stack![content, overlay].into()
            }
            None => content,
        }
    }

    /// The labels of the tab strip of `win`.
    fn tab_labels(&self, win: &Win, now: Instant) -> Vec<TabLabel> {
        let slots = win.tab_slots();
        let layout = win.strip();
        slots
            .iter()
            .enumerate()
            .map(|(slot, &(index, left))| (slot, &win.tabs[index], left))
            .map(|(slot, tab, left)| TabLabel {
                id: tab.id,
                title: self.present_text(Self::tab_label(
                    tab,
                    self.settings.extras.tab_name_from_host,
                )),
                live: tab.panes.iter().any(|(_, pane)| pane.live),
                grouped: tab.group.is_some(),
                broadcast: crate::modules::broadcast::app::receiving(tab),
                hover: win.anims.value(
                    anim::Key::TabHover(tab.id),
                    now,
                    f32::from(win.hovered_tab == Some(tab.id)),
                ),
                select: win.anims.value(
                    anim::Key::TabSelect(tab.id),
                    now,
                    f32::from(tab.id == win.tab().id),
                ),
                finished: tab.finished,
                pinned: tab.pinned,
                shift: left - layout.slot_left(slot)
                    + win.anims.value(anim::Key::TabShift(tab.id), now, 0.0),
                lifted: win
                    .tab_drag
                    .is_some_and(|drag| drag.is_active() && drag.tab == tab.id),
                color: tab.color,
                protected: tab.protected,
                progress: self.tab_progress(tab),
                bell: tab.bell,
            })
            .collect()
    }

    /// What `render` puts over the window's content, bottom to top: the toast, menus, cards and
    /// questions.
    fn overlay_layers<'a>(&'a self, win: &'a Win, now: Instant) -> Vec<Element<'a, Message>> {
        let appear = |key: anim::Key| win.anims.value(key, now, 1.0);
        let mut layers = Vec::new();
        // Below menus and dialogs: a short hint never covers what asks for an answer.
        if let Some(hint) = &win.toast {
            layers.push(toast::view(
                hint,
                Message::ToastDismiss,
                hint.action.map(Message::ToastJump),
            ));
        }
        // The context menu covers the whole window view (mouse position = window coordinates).
        if let Some(state) = win.menu {
            layers.push(
                menu::overlay(
                    state,
                    &self.keymap,
                    appear(anim::Key::Menu),
                    win.menu_highlight,
                    win.menu_plugins
                        .iter()
                        .map(|entry| entry.label.clone())
                        .collect(),
                    win.menu_modules
                        .iter()
                        .map(|entry| entry.label.clone())
                        .collect(),
                )
                .map(Message::Menu),
            );
        }
        if let Some(state) = &win.profile_menu {
            layers.push(
                profile_menu::overlay(state, appear(anim::Key::Menu)).map(Message::ProfileMenu),
            );
        }
        if let Some(state) = &win.broadcast_menu {
            layers.push(
                crate::modules::broadcast::menu::overlay(state, appear(anim::Key::Menu))
                    .map(Message::BroadcastMenu),
            );
        }
        layers.extend(self.present_menu(win, appear(anim::Key::Menu)));
        layers.extend(self.meter_card(win));
        if let Some(state) = win.tab_menu {
            layers.push(
                tabmenu::overlay(
                    state,
                    &self.keymap,
                    appear(anim::Key::Menu),
                    self.target_labels(win),
                )
                .map(Message::TabMenu),
            );
        }
        if let Some(pending) = &win.pending_paste {
            layers.push(
                Element::from(crate::modules::broadcast::ring::confirm_dialog(
                    pending,
                    appear(anim::Key::PasteConfirm),
                    win.confirm_focus.shown(),
                ))
                .map(Message::Broadcast),
            );
        }
        if let Some(pending) = &win.pending_run {
            layers.push(
                Element::from(guard::confirm_dialog(
                    pending,
                    appear(anim::Key::RunConfirm),
                    win.confirm_focus.shown(),
                ))
                .map(Message::Guard),
            );
        }
        if let Some(pending) = &win.link_confirm {
            layers.push(
                Element::from(linkcard::dialog(
                    pending,
                    appear(anim::Key::LinkConfirm),
                    win.confirm_focus.shown(),
                ))
                .map(Message::LinkCard),
            );
        }
        layers.extend(
            self.remote_confirm_card(appear(anim::Key::RemoteConfirm), win.confirm_focus.shown()),
        );
        layers.extend(
            self.secret_access_card(appear(anim::Key::SecretAccess), win.confirm_focus.shown()),
        );
        layers.extend(self.rights_card(
            appear(anim::Key::RightsPrompt),
            win.confirm_focus.shown(),
            win.window_height,
        ));
        if let Some(pending) = &win.snippet_scope_confirm {
            layers.push(
                Element::from(snippet_scope::dialog(
                    pending,
                    appear(anim::Key::SnippetScopeConfirm),
                    win.confirm_focus.shown(),
                ))
                .map(Message::SnippetScope),
            );
        }
        if let Some(dialog) = &win.host_dialog {
            layers.push(
                dialog
                    .view(appear(anim::Key::HostDialog))
                    .map(Message::HostDialog),
            );
        }
        if let Some(card) = &win.snippet_card {
            layers.push(
                card.view(appear(anim::Key::SnippetCard))
                    .map(Message::SnippetCard),
            );
        }
        layers.extend(self.watch_card_layer(win, appear(anim::Key::Watch), now));
        layers.extend(self.runbook_card_layer(win, appear(anim::Key::RunbookCard)));
        layers.extend(self.dnd_card_layer(win, appear(anim::Key::DropCard)));
        if let Some(picker) = &win.picker {
            layers.push(picker.view(appear(anim::Key::Picker)).map(Message::Picker));
        }
        if let Some(pick) = &win.broadcast_pick {
            layers.push(
                pick.view(appear(anim::Key::BroadcastPick))
                    .map(Message::BroadcastPick),
            );
        }
        if let Some(layer) = win.broadcast_card.as_ref().and_then(|card| {
            crate::modules::broadcast::app::card_view(
                card,
                &self.compare,
                appear(anim::Key::BroadcastCard),
            )
        }) {
            layers.push(layer);
        }
        if let Some(palette) = &win.palette {
            layers.push(
                palette
                    .view(appear(anim::Key::Palette))
                    .map(Message::Palette),
            );
        }
        if let Some(card) = &win.all_search {
            layers.push(
                card.view(appear(anim::Key::AllSearch))
                    .map(Message::AllSearch),
            );
        }
        if let Some(card) = &win.jobs {
            layers.push(card.view(appear(anim::Key::Jobs)).map(Message::Jobs));
        }
        if let Some(card) = &win.whats_new {
            layers.push(
                card.view(appear(anim::Key::WhatsNew), card.focus.shown())
                    .map(Message::WhatsNew),
            );
        }
        if let Some(card) = &win.failures {
            layers.push(
                failures::view(
                    self.failure_rows(card.filter()),
                    card,
                    appear(anim::Key::Failures),
                    card.focus.shown(),
                )
                .map(Message::Failures),
            );
        }
        if let Some(card) = &win.tunnel_list {
            layers.push(
                tunnel_list::view(
                    self.tunnel_rows(card.host.as_deref()),
                    card,
                    appear(anim::Key::Tunnels),
                    card.focus.shown(),
                )
                .map(Message::Tunnel),
            );
        }
        if let Some(card) = &win.evidence_logs {
            layers.push(
                modules::case::evidence_list::view(
                    card,
                    appear(anim::Key::EvidenceLogs),
                    clock::now_millis(),
                )
                .map(|msg| Message::Evidence(modules::case::evidence_app::Event::Ui(msg))),
            );
        }
        if let Some(card) = &win.table {
            layers.push(table_card::view(card, appear(anim::Key::Table)).map(Message::Table));
        }
        if let Some(card) = &win.secret_card {
            layers.push(
                modules::secrets::card::view(card, appear(anim::Key::SecretCard))
                    .map(|msg| Message::Secrets(modules::secrets::app::Msg::Card(msg))),
            );
        }
        if let Some(card) = &win.outdiff {
            layers.push(outdiff_card::view(card, appear(anim::Key::OutDiff)).map(Message::OutDiff));
        }
        if let Some(card) = &win.decoder {
            layers.push(
                modules::soc::decoder_card::view(card, appear(anim::Key::Decoder))
                    .map(Message::Decoder),
            );
        }
        if let Some(card) = &win.iocs {
            layers.push(
                modules::soc::iocs_card::view(card, appear(anim::Key::Iocs)).map(Message::Iocs),
            );
        }
        layers.extend(self.docs_layer(win, appear(anim::Key::Docs)));
        if let Some(card) = &win.case_card {
            layers.push(
                modules::case::card::view(card, self.case.as_ref(), appear(anim::Key::Case))
                    .map(|msg| Message::Case(modules::case::app::Event::Ui(msg))),
            );
        }
        if let Some(card) = &win.timeline {
            layers.push(
                modules::soc::timeline_card::view(card, appear(anim::Key::Timeline))
                    .map(|msg| Message::Timeline(modules::soc::timeline_app::Event::Ui(msg))),
            );
        }
        if let Some(card) = &win.triage {
            layers.push(
                modules::soc::triage_card::view(card, appear(anim::Key::Triage))
                    .map(|msg| Message::Triage(modules::soc::triage_app::Event::Ui(msg))),
            );
        }
        // The settings dialog covers everything, the menu included.
        if let Some(dialog) = self
            .settings_dialog
            .as_ref()
            .filter(|_| self.settings_window == Some(win.key))
        {
            layers.push(
                dialog
                    .view(
                        &self.settings,
                        &self.keymap,
                        &self.update_check,
                        appear(anim::Key::Settings),
                    )
                    .map(Message::Settings),
            );
        }
        if let Some(pending) = &win.pending_group {
            layers.push(
                group::confirm_dialog(
                    pending,
                    appear(anim::Key::GroupConfirm),
                    pending.focus.shown(),
                )
                .map(Message::GroupConfirm),
            );
        }
        // Except the question before protected tabs close: it can come at any time (the
        // window is closed from outside, a shell ends), so it is on top and gets the keys first.
        if let Some(pending) = &win.pending_close {
            layers.push(
                tabmenu::confirm_dialog(
                    pending,
                    appear(anim::Key::CloseConfirm),
                    win.confirm_focus.shown(),
                )
                .map(Message::CloseConfirm),
            );
        }
        layers
    }

    /// Bar with hints for the user (problems with the config file etc.) until they close it.
    fn notice_bar(&self) -> Option<Element<'_, Message>> {
        if self.notices.is_empty() {
            return None;
        }
        let lines = column(
            self.notices
                .iter()
                .take(MAX_NOTICES_SHOWN)
                .map(|notice| text(notice.as_str()).size(theme::dim::font_ui()).into()),
        )
        .spacing(theme::dim::space_xxs())
        .width(Length::Fill);
        let close = Self::bar_button(
            "Close",
            theme::ButtonKind::Secondary,
            Message::NoticesDismiss,
        );
        Some(Self::banner(overlay::bar_row(lines.into(), vec![close])))
    }

    /// A button of a banner; it takes part in the keyboard focus of the bars.
    fn bar_button(
        label: &'static str,
        kind: theme::ButtonKind,
        message: Message,
    ) -> Element<'static, Message> {
        focus::control(
            overlay::compact_action(tr(label), kind, Some(message.clone())),
            focus::Spec::press(Some(message)),
            theme::dim::radius_button(),
        )
    }

    /// A banner under the title bar: a soft strip with the same gap to the window edge as the panes.
    fn banner(content: Element<'_, Message>) -> Element<'_, Message> {
        let gap = theme::dim::pane_gap();
        container(overlay::bar(content, overlay::BarKind::Accent))
            .padding(Padding {
                top: 0.0,
                right: gap,
                bottom: gap,
                left: gap,
            })
            .into()
    }

    /// Quiet hint after a crash: where the report is; it does not block anything.
    fn crash_banner(&self) -> Option<Element<'_, Message>> {
        let path = self.crash_hint.as_ref()?;
        let home = std::env::var("HOME").ok();
        let shown = crashlog::hint_path(path, home.as_deref());
        let message = text(i18n::fill(
            tr("Patina closed unexpectedly last time. Crash report: {path}"),
            &[("path", shown.as_str())],
        ))
        .size(theme::dim::font_ui())
        .width(Length::Fill);
        let buttons = vec![
            Self::bar_button(
                "Copy path",
                theme::ButtonKind::Secondary,
                Message::CrashHintCopy,
            ),
            Self::bar_button(
                "Close",
                theme::ButtonKind::Secondary,
                Message::CrashHintDismiss,
            ),
        ];
        Some(Self::banner(overlay::bar_row(message.into(), buttons)))
    }

    /// Subtle notice at the top of the window while there is something to say about updates.
    fn update_banner(&self) -> Option<Element<'_, Message>> {
        let action = |label: &'static str, message: Message| {
            Self::bar_button(label, theme::ButtonKind::Secondary, message)
        };
        let (message, buttons): (String, Vec<Element<'_, Message>>) = match &self.update {
            UpdateState::Idle => return None,
            UpdateState::Available(a) if a.installable() => (
                tr("Patina {version} is available.").replace("{version}", &a.version),
                vec![
                    Self::bar_button(
                        "Update now",
                        theme::ButtonKind::Primary,
                        Message::UpdateAccept,
                    ),
                    action("Later", Message::UpdateDismiss),
                ],
            ),
            UpdateState::Available(a) => (
                tr("Patina {version} is available. {hint}")
                    .replace("{version}", &a.version)
                    .replace("{hint}", &a.manual_hint()),
                vec![action("Later", Message::UpdateDismiss)],
            ),
            UpdateState::Installing(a) => (
                tr("Downloading and verifying Patina {version}…").replace("{version}", &a.version),
                vec![],
            ),
            UpdateState::Installed(version) => (
                tr("Patina {version} is installed. Restart Patina to use it.")
                    .replace("{version}", version),
                vec![action("Close", Message::UpdateDismiss)],
            ),
            UpdateState::Failed(error) => (
                tr("Update failed: {error}").replace("{error}", error),
                vec![action("Close", Message::UpdateDismiss)],
            ),
        };
        let message = text(message)
            .size(theme::dim::font_ui())
            .width(Length::Fill);
        Some(Self::banner(overlay::bar_row(message.into(), buttons)))
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            // The search bar's input field handles Escape and Alt+C first; they
            // still apply to the search. Everything else only arrives if it was left unhandled.
            iced::event::listen_with(|event, status, window| {
                let message = match event {
                    iced::Event::Keyboard(event)
                        if debug_keys() && debug_key_event(&event, status) =>
                    {
                        None
                    }
                    iced::Event::Keyboard(event) if status == iced::event::Status::Captured => {
                        Some(Message::SearchKey(event))
                    }
                    iced::Event::Keyboard(event) => Some(Message::Key(event)),
                    iced::Event::Window(iced::window::Event::Focused) => {
                        Some(Message::WindowFocus(true))
                    }
                    iced::Event::Window(iced::window::Event::Unfocused) => {
                        Some(Message::WindowFocus(false))
                    }
                    iced::Event::Mouse(iced::mouse::Event::CursorLeft) => {
                        Some(Message::PointerLeft)
                    }
                    // A plugin file dropped on the window opens its install review (X11 only:
                    // winit has no file drops on Wayland).
                    iced::Event::Window(iced::window::Event::FileDropped(path))
                        if crate::settings_plugins::is_plugin_file(&path) =>
                    {
                        Some(Message::Plugin(plugin_app::Msg::Page(
                            plugin_app::page::Msg::Dropped(path),
                        )))
                    }
                    // An export file opens the import with its preview.
                    iced::Event::Window(iced::window::Event::FileDropped(path))
                        if transfer::files::is_export_file(&path) =>
                    {
                        Some(Message::Transfer(transfer_app::Msg::Dropped(path)))
                    }
                    // Any other file goes to the pane under the pointer (see `dnd_app.rs`).
                    iced::Event::Window(iced::window::Event::FileDropped(path)) => {
                        Some(Message::Dnd(dnd_app::Msg::Dropped(path)))
                    }
                    _ => None,
                };
                message.map(|message| in_window(window, message))
            }),
            if self.settings.general.check_updates {
                updater::subscription().map(Message::UpdateFound)
            } else {
                Subscription::none()
            },
            iced::window::resize_events()
                .map(|(id, size)| in_window(id, Message::WindowResized(size))),
            iced::window::close_requests().map(|id| in_window(id, Message::CloseRequested)),
            // Later starts of Patina (nothing without the socket, see `instance.rs`).
            Subscription::run(instance_requests),
            // SIGTERM and SIGHUP (nothing without the handlers, see `quit_signal.rs`).
            Subscription::run(quit_signals),
        ];
        // One timer for both chores (each message makes the window redraw); it only
        // exists while a chore has something to do: the layout is remembered, or
        // connections are recorded for the host history.
        if self.housekeeping_wanted() {
            subscriptions.push(Subscription::run(housekeeping_ticks));
        }
        // While the vault is unlocked: it locks after the idle time and on a screen lock.
        if self.secrets_revealing() {
            subscriptions.push(Subscription::run(secrets_reveal_ticks));
        }
        if self.secrets.is_unlocked() {
            subscriptions.push(Subscription::run(secrets_ticks));
        }
        // Redraws of panes whose output came within a frame of their last picture.
        if self.frame_pace.wants_ticks(Instant::now()) {
            subscriptions.push(Subscription::run(frame_pace::ticks));
        }
        // A pressed tab follows the pointer; the release can happen anywhere in the window.
        if self.windows().any(|win| win.tab_drag.is_some()) {
            subscriptions.push(iced::event::listen_with(|event, _status, window| {
                let message = match event {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                        Message::TabDragMove(position)
                    }
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Message::TabDragEnd,
                    _ => return None,
                };
                Some(in_window(window, message))
            }));
        }
        // A tab released outside its window: the next window the pointer moves over is where it
        // was dropped; without one soon it opens in a window of its own.
        if self.pending_tear.is_some() {
            subscriptions.push(iced::event::listen_with(
                |event, _status, window| match event {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                        Some(in_window(window, Message::TearLanded(position)))
                    }
                    _ => None,
                },
            ));
            subscriptions.push(Subscription::run(windows::tear_ticks));
        }
        // While a tab is renamed, a click elsewhere keeps the name (the field lost the focus).
        if self.windows().any(|win| win.tab_rename.is_some()) {
            subscriptions.push(iced::event::listen_with(|event, _status, window| {
                matches!(
                    event,
                    iced::Event::Mouse(iced::mouse::Event::ButtonPressed(_))
                )
                .then(|| in_window(window, Message::TabRenameClick))
            }));
        }
        // A pane name is pressed: follow the pointer and the release anywhere in the window.
        if self.windows().any(|win| win.pane_drag.is_some()) {
            subscriptions.push(iced::event::listen_with(|event, _status, window| {
                let message = match event {
                    iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                        Message::PaneDragMove(position)
                    }
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left,
                    )) => Message::PaneDragRelease,
                    _ => return None,
                };
                Some(in_window(window, message))
            }));
        }
        subscriptions.push(self.blink_subscription());
        subscriptions.push(self.meter_subscription());
        subscriptions.push(self.plugin_subscription());
        subscriptions.push(self.git_subscription());
        subscriptions.push(self.checks_subscription());
        subscriptions.push(self.files_follow_subscription());
        subscriptions.push(self.vpn_subscription());
        subscriptions.push(self.share_subscription());
        subscriptions.push(self.remote_devices_subscription());
        subscriptions.push(self.secret_access_subscription());
        subscriptions.push(self.rights_subscription());
        subscriptions.push(self.remote_paths_subscription());
        subscriptions.push(self.remote_shells_subscription());
        if self.windows().any(|win| win.toast.is_some()) {
            subscriptions.push(Subscription::run(toast_ticks));
        }
        if self.windows().any(|win| win.jobs.is_some()) {
            subscriptions.push(Subscription::run(jobs::ticks));
        }
        subscriptions.push(self.agents_subscription());
        // The visual bell and "Focus follows the mouse" tick only while they wait for time.
        if self.bell_flashing(Instant::now()) {
            subscriptions.push(Subscription::run(extras_app::bell_ticks));
        }
        if self.windows().any(|win| win.hover_focus.is_some()) {
            subscriptions.push(Subscription::run(extras_app::focus_follow_ticks));
        }
        if self.windows().any(|win| win.select_scroll.is_some()) {
            subscriptions.push(Subscription::run(extras_app::select_scroll_ticks));
        }
        // The comparison of a broadcast command looks at its panes only while it collects.
        if self.compare.run.is_some() {
            subscriptions.push(Subscription::run(compare_app::ticks));
        }
        // Watch mode looks at its panes only while a watch runs (or one's pane is gone).
        if self.watch_ticking() {
            subscriptions.push(Subscription::run(watch_app::ticks));
        }
        // A starting or stopping tunnel is looked at until it is up or gone.
        if self.tunnels.ticking() {
            subscriptions.push(Subscription::run(tunnel_app::ticks));
        }
        // The frame tick exists only while a transition is in flight.
        if self.windows().any(|win| win.anims.is_active()) {
            subscriptions.push(Subscription::run(anim_ticks));
        }
        // Checking the desktop's scheme only makes sense while the scheme follows it.
        if self.scheme_watch_wanted() {
            subscriptions.push(Subscription::run(scheme_watch));
        }
        // The search timer exists only while output waits to be searched.
        if self.search_pending() {
            subscriptions.push(Subscription::run(search_ticks));
        }
        // The same for a log that a preview pane follows.
        if self.previews_tick_wanted() {
            subscriptions.push(Subscription::run(preview_ticks));
        }
        // The same for a prompt that could not be read (the terminal was busy, see
        // `Pane::follow_prompt`): not left to the housekeeping, which may not run at all.
        if self.prompt_retry_wanted() {
            subscriptions.push(Subscription::run(prompt_ticks));
        }
        if let Some(dialog) = &self.settings_dialog {
            subscriptions.push(dialog.subscription().map(Message::Settings));
            subscriptions.push(dialog.clock().map(Message::Settings));
            // A click may have put the cursor into a text field; its keys are then the field's.
            subscriptions.push(iced::event::listen_with(|event, _status, _window| {
                matches!(
                    event,
                    iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                        iced::mouse::Button::Left
                    ))
                )
                .then_some(Message::SettingsClick)
            }));
        }
        // One timer watches the config file, the snippets and layouts files and the folder of
        // color scheme files.
        let watched: Vec<PathBuf> = self
            .config_file
            .path
            .iter()
            .chain(self.snippets_file.path.iter())
            .chain(self.rules_file.path.iter())
            .chain(self.tunnels_file.path.iter())
            .chain(self.workspaces_file.path.iter())
            .chain(self.layouts_file.path.iter())
            .chain(self.selections.path.iter())
            .chain(self.themes_dir.path.iter())
            .cloned()
            .chain(self.inventory.watched())
            .collect();
        if !watched.is_empty() {
            subscriptions.push(config::poll(watched).map(|()| Message::ConfigPoll));
        }
        Subscription::batch(subscriptions)
    }

    /// Does a pane of the visible tab, or one that waits for a command's end, wait for a look
    /// at its prompt (see `Message::PromptTick`)?
    fn prompt_retry_wanted(&self) -> bool {
        self.settings.terminal.highlight_user_host
            && self.windows().any(|win| {
                win.tabs.iter().enumerate().any(|(index, tab)| {
                    tab.panes.iter().any(|(_, pane)| {
                        pane.prompt_due && (index == win.active || pane.follows_prompt_hidden())
                    })
                })
            })
    }

    /// Is there a chore for the housekeeping timer (see `Message::Housekeeping`)?
    fn housekeeping_wanted(&self) -> bool {
        (self.state_file.is_some()
            && (self.settings.general.restore_session || self.recovery.enabled))
            || self.settings.hosts.history
            || self.settings.extras.tab_name_from_host
            || self.progress_shown()
            || self.recording_sweep.waiting()
            || self.settings.recording.keep_days != 0
            || self.auto_record_wanted()
            || self.net_watch_wanted()
            || !self.clips.borrow().is_empty()
    }

    /// A pane whose event loop has ended without an exit (a bug, or a PTY that failed, see
    /// `Session::take_dead_loop`) would stay on screen, frozen. It ends like a pane whose
    /// process exited, and a notice says so.
    fn end_dead_loop(&mut self, index: usize, handle: PaneId) -> Task<Message> {
        log::error!(target: "patina::session", "the terminal thread of a pane ended unexpectedly");
        self.add_notice(
            i18n::tr("A terminal ended unexpectedly. Its pane was closed or marked as ended.")
                .to_owned(),
        );
        self.pane_exited(index, handle, None)
    }

    /// The scheme a pane is drawn in when its profile has one of its own (`None`: the window's).
    fn pane_scheme(&self, pane: &Pane) -> Option<colors::Scheme> {
        let profile = self.settings.profiles.get(pane.profile.as_deref()?)?;
        match profile.scheme? {
            // "Follow the system" follows the window when it does; otherwise the desktop's
            // scheme as it was when the profile's setting was applied.
            config::SchemeSetting::System => Some(match self.settings.appearance.scheme {
                config::SchemeSetting::System => colors::scheme(),
                _ => self.system_scheme.unwrap_or(colors::scheme()),
            }),
            fixed => fixed.scheme(),
        }
    }

    /// Asks the desktop for its scheme, when a profile wants "follow the system" while the window
    /// does not and nothing is known yet. (While the window follows the system itself,
    /// `apply_settings` asks.) Before the window is up this happens right here; later in the
    /// background (`ask_system_scheme_if_wanted`). Afterwards `scheme_watch` keeps it fresh
    /// (`scheme_watch_wanted`).
    fn note_system_scheme(&mut self) {
        let wanted = self.settings.appearance.scheme != config::SchemeSetting::System
            && self
                .settings
                .profiles
                .list
                .iter()
                .any(|profile| profile.scheme == Some(config::SchemeSetting::System));
        if wanted && self.system_scheme.is_none() {
            if self.booted {
                self.scheme_request = true;
            } else if !cfg!(test) {
                self.system_scheme = Some(colors::detect_system_scheme());
            }
        }
    }

    /// Does anything in the window follow the desktop's scheme: the window itself, or an open
    /// pane whose profile says so?
    fn scheme_watch_wanted(&self) -> bool {
        self.settings.appearance.scheme == config::SchemeSetting::System
            || self
                .windows()
                .flat_map(|win| &win.tabs)
                .flat_map(|tab| tab.panes.iter())
                .any(|(_, pane)| {
                    pane.profile
                        .as_deref()
                        .and_then(|name| self.settings.profiles.get(name))
                        .is_some_and(|profile| {
                            profile.scheme == Some(config::SchemeSetting::System)
                        })
                })
    }

    /// Starts the background question that `apply_settings` asked for. The UI thread never waits
    /// for the desktop; the answer comes as `Message::SchemeDetected`.
    fn ask_system_scheme_if_wanted(&mut self) -> Task<Message> {
        if !std::mem::take(&mut self.scheme_request) || self.scheme_in_flight {
            // A question that is out already brings the answer for this request too.
            return Task::none();
        }
        // No answer at all means dark while nothing is known (see `Message::SchemeDetected`).
        self.start_scheme_question(
            Instant::now(),
            colors::Ask::PortalFirst(portal::READ_TIMEOUT),
        )
    }

    /// Asks the desktop for its scheme on a thread of its own; the UI never waits for it. The
    /// answer comes as `Message::SchemeDetected`. The callers decide whether a question is due.
    fn start_scheme_question(&mut self, now: Instant, ask: colors::Ask) -> Task<Message> {
        self.scheme_asked = Some(now);
        self.scheme_in_flight = true;
        Task::perform(
            updater::blocking(move || colors::system_scheme(ask)),
            |answer| Message::SchemeDetected(answer.ok().flatten()),
        )
    }

    /// The desktop's scheme is `scheme` (an answer or a change the portal reported).
    fn system_scheme_known(&mut self, scheme: colors::Scheme) {
        let moved = self.system_scheme.replace(scheme) != Some(scheme);
        if self.settings.appearance.scheme == config::SchemeSetting::System {
            // The setting may have been changed while the question was out: only then is the answer used.
            if let Some(scheme) = colors::scheme_change(colors::scheme(), Some(scheme)) {
                self.apply_scheme(scheme);
            }
        } else if moved {
            // Panes whose profile follows the desktop are drawn from a cache.
            self.clear_profile_pane_caches();
        }
    }

    /// Does any open search have output it has not looked at yet?
    fn search_pending(&self) -> bool {
        self.windows().map(Win::tab).any(|tab| {
            tab.panes
                .iter()
                .any(|(_, pane)| pane.search.as_ref().is_some_and(SearchState::pending))
        })
    }

    /// A tab has come into view: its panes missed the redraws and search scans of the output that
    /// arrived meanwhile, so they are drawn afresh and searched now.
    fn tab_shown(&mut self) {
        self.catch_up_prompts();
        self.editor_refresh_all();
        let Some(tab) = self.w.tabs.get_mut(self.w.active) else {
            return;
        };
        for (_, pane) in tab.panes.iter_mut() {
            pane.cache.clear();
            if let Some(search) = &mut pane.search {
                if search.pending() {
                    // Once, whatever the pacing says: the user is looking at it now.
                    search.refresh(&pane.session.term.lock());
                }
            }
        }
    }

    /// Looks at the prompts of the visible tab's panes (and of panes that wait for a command's
    /// end, in any tab) that had output nobody has looked at yet (see `Pane::follow_prompt`).
    fn catch_up_prompts(&mut self) {
        if !self.settings.terminal.highlight_user_host {
            return;
        }
        let metrics = self.metrics;
        let now = Instant::now();
        let mut ended = Vec::new();
        for win in self.windows_mut() {
            let active = win.active;
            for (index, tab) in win.tabs.iter_mut().enumerate() {
                let maximised = tab.panes.maximized();
                for (handle, pane) in tab.panes.iter_mut() {
                    if pane.prompt_due && (index == active || pane.follows_prompt_hidden()) {
                        pane.follow_prompt(maximised == Some(handle), metrics);
                        if let Some(duration) = pane.prompt_back(now) {
                            ended.push((pane.id, duration));
                        }
                    }
                }
            }
        }
        for (pane, duration) in ended {
            self.prompt_ended(pane, duration);
        }
    }

    /// Window title: title of the active tab (the shell's title in the focused pane).
    #[cfg(test)]
    fn title(&self) -> String {
        Self::tab_title(self.tab(), self.settings.extras.tab_name_from_host)
            .unwrap_or(APP_TITLE)
            .to_owned()
    }

    fn theme(&self) -> Theme {
        let t = theme::tokens();
        Theme::custom(
            colors::scheme().name(),
            iced::theme::Palette {
                background: t.window,
                text: t.text,
                primary: t.verdigris,
                success: t.verdigris_hover,
                warning: t.copper,
                danger: t.live_text,
            },
        )
    }

    /// Activates a color scheme. Widget styles read the palette at draw time;
    /// the terminal canvases additionally need their caches cleared.
    fn apply_scheme(&self, scheme: colors::Scheme) {
        colors::set_scheme(scheme);
        self.clear_pane_caches();
    }

    /// The terminal canvases are drawn again (colours or the opacity changed).
    fn clear_pane_caches(&self) {
        for tab in self.windows().flat_map(|win| &win.tabs) {
            for (_, pane) in tab.panes.iter() {
                pane.cache.clear();
            }
        }
    }
}

/// The answer to a program's question about a colour (OSC 4, 10, 11, 12): the colour the pane is
/// drawn in, in the format the program asked for.
fn color_answer(
    palette: &colors::Palette,
    index: usize,
    overrides: &alacritty_terminal::term::color::Colors,
    format: &(dyn Fn(Rgb) -> String + Send + Sync),
) -> String {
    format(colors::rgb_for_index_in(palette, index, overrides))
}

/// Names of the saved host lists (an unreadable file: none).
fn saved_list_names() -> Vec<String> {
    crate::inventory_lists::saved()
        .into_iter()
        .map(|list| list.name)
        .collect()
}

/// The "Open hosts" dialog.
impl App {
    /// Opens the dialog (one at a time) with the focus in its list field. The
    /// names of the saved host lists are read once, for the "replaces" hint.
    fn open_host_dialog(&mut self) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        if self.w.host_dialog.is_none() {
            focus::clear(focus::Scope::HostDialog);
        }
        let dialog = self
            .w
            .host_dialog
            .get_or_insert_with(|| hostdialog::State::new(saved_list_names()));
        iced::widget::operation::focus(dialog.editor_id.clone())
    }

    /// Opens the dialog filled with a saved host list (from the command palette). The
    /// hosts are only opened when the user presses "Open"; a list that is gone or
    /// unreadable opens the empty dialog.
    fn open_host_dialog_with_list(&mut self, name: &str) -> Task<Message> {
        let list = crate::inventory_lists::saved()
            .into_iter()
            .find(|list| list.name == name);
        let Some(list) = list else {
            return self.open_host_dialog();
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::HostDialog);
        let dialog = hostdialog::State::with_list(saved_list_names(), &list);
        let focus = iced::widget::operation::focus(dialog.editor_id.clone());
        self.w.host_dialog = Some(dialog);
        focus
    }

    /// Handles a message of the dialog; "Open" saves the list if asked to and opens the hosts.
    /// Nothing while the question before closing covers it (its text stays as it was).
    fn host_dialog_message(&mut self, message: hostdialog::Msg) -> Task<Message> {
        if self.w.pending_close.is_some() || self.w.pending_group.is_some() {
            return Task::none();
        }
        let Some(dialog) = &mut self.w.host_dialog else {
            return Task::none();
        };
        match dialog.update(message) {
            hostdialog::Outcome::Nothing => Task::none(),
            hostdialog::Outcome::Cancel => {
                self.w.host_dialog = None;
                Task::none()
            }
            hostdialog::Outcome::Open(request) => {
                self.w.host_dialog = None;
                // A failed save (or the backup it made) is reported, the hosts are opened anyway.
                if let (Some(list), Some(path)) =
                    (request.save, crate::inventory_lists::default_path())
                {
                    match crate::inventory_lists::add_list_keeping_mark(&path, list) {
                        Ok(None) => {}
                        Ok(Some(notice)) | Err(notice) => self.add_notice(notice),
                    }
                }
                // Each host carries its login (its own user@host, else the list's user).
                self.open_hosts(request.name, request.hosts, None)
            }
        }
    }

    /// Keys the dialog's fields left unhandled: nothing reaches the shell. Escape
    /// cancels, Ctrl+Enter opens.
    fn host_dialog_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            self.w.host_dialog = None;
            return Task::none();
        }
        if hostdialog::is_open_chord(key, modifiers) {
            return self.host_dialog_message(hostdialog::Msg::Open);
        }
        // Tab, Shift+Tab, Enter and Space operate the controls.
        let Some(dialog) = self.w.host_dialog.as_mut() else {
            return Task::none();
        };
        let (message, task) = dialog.key(key, modifiers);
        let task = task.map(Message::HostDialog);
        match message {
            Some(message) => Task::batch([task, self.host_dialog_message(message)]),
            None => task,
        }
    }
}

/// The tab menu, renaming, pinning, protecting, duplicating and closing tabs.
impl App {
    /// Opens the menu of tab `id` below it.
    fn open_tab_menu(&mut self, id: TabId) {
        let Some(index) = self.tab_index(id) else {
            return;
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.broadcast_menu = None;
        self.w.input_line_focused = false;
        self.finish_tab_rename(true);
        self.w.tab_drag = None;
        let layout = self.strip();
        let x = layout.slot_left(index) - self.w.tab_scroll - titlebar::strip_x(0.0, 0.0);
        let hosts = self.host_actions(index);
        let tab = &self.w.tabs[index];
        self.w.tab_menu = Some(tabmenu::State {
            tab: id,
            position: iced::Point::new(
                x.max(0.0),
                theme::dim::header_height() - theme::dim::space_xs(),
            ),
            pinned: tab.pinned,
            protected: tab.protected,
            color: tab.color,
            others: self.w.tabs.len() > 1,
            right: index + 1 < self.w.tabs.len(),
            new_window: self.w.tabs.len() > 1,
            hosts,
            targets: self.move_targets().len() as u8,
            highlight: None,
        });
    }

    fn tab_menu_message(&mut self, message: tabmenu::Message) -> Task<Message> {
        self.w.tab_menu = None;
        match message {
            tabmenu::Message::Dismiss => Task::none(),
            tabmenu::Message::Choose(id, choice) => self.tab_choice(id, choice),
        }
    }

    /// Carries out a choice of the tab menu (or the palette) for tab `id`.
    fn tab_choice(&mut self, id: TabId, choice: tabmenu::Choice) -> Task<Message> {
        use tabmenu::Choice;
        let Some(index) = self.tab_index(id) else {
            return Task::none();
        };
        match choice {
            Choice::Rename => return self.open_tab_rename(id),
            Choice::Color(color) => self.w.tabs[index].color = color,
            Choice::TogglePin => self.set_pinned(index, !self.w.tabs[index].pinned),
            Choice::ToggleProtect => self.w.tabs[index].protected = !self.w.tabs[index].protected,
            Choice::Duplicate => self.duplicate_tab(index),
            Choice::CopyHosts => return self.copy_tab_hosts(index),
            Choice::Group(action) => return self.group_action(index, action),
            Choice::Failures => return self.open_failures(Some(index)),
            Choice::MoveToNewWindow => return self.move_tab_to(id, None, None),
            Choice::MoveToWindow(target) => {
                let key = self.move_targets().get(usize::from(target)).copied();
                if let Some(key) = key {
                    return self.move_tab_to(id, Some(key), None);
                }
            }
            Choice::CloseOthers => {
                let others = self
                    .w
                    .tabs
                    .iter()
                    .map(|tab| tab.id)
                    .filter(|other| *other != id);
                return self.close_tabs_checked(others.collect());
            }
            Choice::CloseRight => {
                let right = self.w.tabs[index + 1..].iter().map(|tab| tab.id).collect();
                return self.close_tabs_checked(right);
            }
            Choice::Close => return self.close_tabs_checked(vec![id]),
        }
        Task::none()
    }

    /// Keys of the open tab menu (see `tabmenu::key`); `None` for any other key, which
    /// closes the menu.
    fn tab_menu_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<Message>> {
        let state = self.w.tab_menu.as_mut()?;
        match tabmenu::key(state, key, modifiers) {
            tabmenu::Step::Moved => Some(Task::none()),
            tabmenu::Step::Choose(choice) => {
                let id = state.tab;
                Some(self.tab_menu_message(tabmenu::Message::Choose(id, choice)))
            }
            tabmenu::Step::Close => {
                self.w.tab_menu = None;
                Some(Task::none())
            }
            tabmenu::Step::Other => None,
        }
    }

    /// Pins the tab at `index` (it moves behind the last pinned tab) or unpins it (it moves
    /// in front of the first unpinned tab). The shown tab stays the same.
    fn set_pinned(&mut self, index: usize, pinned: bool) {
        if self.w.tabs[index].pinned == pinned {
            return;
        }
        let shown = self.tab().id;
        let mut tab = self.w.tabs.remove(index);
        tab.pinned = pinned;
        let at = self.pinned_count();
        self.w.tabs.insert(at, tab);
        self.w.active = self.tab_index(shown).unwrap_or(0);
    }

    /// Opens a copy of the tab at `index` beside it: the same split layout, directories,
    /// profiles, pane and tab names and options. Host panes come back disconnected (as after
    /// a restart): nothing connects by itself.
    fn duplicate_tab(&mut self, index: usize) {
        // A tmux tab is tmux's (the snapshot leaves tmux tabs out).
        if self.w.tabs.get(index).is_some_and(|tab| tab.tmux.is_some()) {
            self.show_toast(tr("Not available in tmux tabs.").to_owned());
            return;
        }
        // Nor is the read-only tab of a watched pane.
        if self.w.tabs.get(index).is_some_and(|tab| tab.shared_view) {
            return;
        }
        let kept = self
            .w
            .tabs
            .iter()
            .take(index)
            .filter(|tab| tab.kept())
            .count();
        let mut saved = self.window_snapshot();
        if kept >= saved.tabs.len() {
            return;
        }
        let mut tab = saved.tabs.swap_remove(kept);
        // A copy does not join the host group, and so it loses the group's "name (1/3)" too.
        if tab.group.take().is_some() {
            tab.title = None;
        }
        let Some((first, _)) = self.append_snapshot(&session_state::Snapshot::new(0, vec![tab]))
        else {
            return;
        };
        // Right beside the original, so also in its area (pinned or not).
        self.w.active = first;
        self.move_tab(first, index + 1);
        self.select_tab(self.w.active);
    }

    /// Appends the tabs of `snapshot` (restored like the session) and points `active` at its
    /// active tab. Returns the index of the first new tab and the snapshot index of every new
    /// tab; `None` when none started (then `active` stays).
    fn append_snapshot(
        &mut self,
        snapshot: &session_state::Snapshot,
    ) -> Option<(usize, Vec<usize>)> {
        let size = grid_size_of(&self.focused().session);
        let before = self.w.tabs.len();
        let active = self.w.active;
        let restored = self.restore_tabs(snapshot, size);
        if self.w.tabs.len() == before {
            self.w.active = active;
            return None;
        }
        // `restore_tabs` points `active` at the snapshot's active tab (if that one started).
        self.w.active = self.w.active.max(before);
        Some((before, restored))
    }

    /// Opens the inline name field of tab `id` (and puts the keyboard focus into it).
    fn open_tab_rename(&mut self, id: TabId) -> Task<Message> {
        let Some(index) = self.tab_index(id) else {
            return Task::none();
        };
        match &self.w.tab_rename {
            // Already open: the focus goes back into it (a double click in it selects a word).
            Some((tab, rename)) if *tab == id => {
                return iced::widget::operation::focus(rename.id.clone())
            }
            Some(_) => self.finish_tab_rename(true),
            None => {}
        }
        self.w.tab_menu = None;
        self.w.input_line_focused = false;
        self.w.tab_drag = None;
        // Only one input field at a time: the pane's search bar and name field close (a name
        // typed there is kept).
        let pane = self.focused().id;
        if self.focused().search.is_some() {
            let _ = self.update_search(pane, SearchMsg::Close);
        }
        if self.focused().rename.is_some() {
            let _ = self.update_rename(pane, RenameMsg::Commit);
        }
        let current = Self::tab_label(&self.w.tabs[index], self.settings.extras.tab_name_from_host);
        let rename = self
            .w
            .tab_rename
            .get_or_insert_with(|| (id, RenameState::new(Some(&current))));
        let focus = iced::widget::operation::focus(rename.1.id.clone());
        focus.chain(iced::widget::operation::select_all(rename.1.id.clone()))
    }

    /// Closes the name field; with `apply` its text becomes the tab's name (empty text: the
    /// automatic title again).
    fn finish_tab_rename(&mut self, apply: bool) {
        let Some((id, rename)) = self.w.tab_rename.take() else {
            return;
        };
        let Some(index) = self.tab_index(id) else {
            return;
        };
        if !apply {
            return;
        }
        let tab = &mut self.w.tabs[index];
        let name = panename::sanitize_name(&rename.value);
        // The automatic title typed back unchanged does not become a fixed name.
        let automatic = {
            let saved = tab.name.take();
            let label = Self::tab_label(tab, self.settings.extras.tab_name_from_host);
            tab.name = saved;
            label
        };
        tab.name = name.filter(|name| tab.name.is_some() || *name != automatic);
    }

    /// Keys of the tab's name field: Enter keeps the text, Escape the old name. `None` for
    /// other keys.
    fn tab_rename_key(&mut self, key: &Key) -> Option<Task<Message>> {
        self.w.tab_rename.as_ref()?;
        match key {
            Key::Named(Named::Enter) => self.finish_tab_rename(true),
            Key::Named(Named::Escape) => self.finish_tab_rename(false),
            _ => return None,
        }
        Some(Task::none())
    }

    /// Closes the tabs `ids`; if one of them is protected, or (with "Ask before closing
    /// running programs") a program other than the shell runs in one, asks first: one
    /// question for both.
    fn close_tabs_checked(&mut self, ids: Vec<TabId>) -> Task<Message> {
        // The tabs of a running tmux connection detach it instead.
        let ids = self.tmux_intercept_close_tabs(ids);
        if ids.is_empty() {
            return Task::none();
        }
        let indices: Vec<usize> = ids.iter().filter_map(|id| self.tab_index(*id)).collect();
        let protected: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|index| self.w.tabs[*index].protected)
            .collect();
        let running = self.running_programs(&indices);
        let busy_tabs = running
            .iter()
            .filter(|(_, names)| !names.is_empty())
            .count();
        let names = extras_app::program_names(&running);
        let why = match protected.as_slice() {
            [] if names.is_empty() => return self.close_tabs_now(&ids),
            [] if ids.len() == 1 => tabmenu::CloseWhy::Running(tabmenu::RunScope::Tab(
                self.question_label(&self.w.tabs[indices[0]]),
            )),
            [] => tabmenu::CloseWhy::Running(tabmenu::RunScope::Tabs(busy_tabs)),
            [index] if ids.len() == 1 => {
                tabmenu::CloseWhy::Tab(self.question_label(&self.w.tabs[*index]))
            }
            _ => tabmenu::CloseWhy::Tabs {
                protected: protected.len(),
            },
        };
        self.ask_close(tabmenu::PendingClose::new(ids, why).running(names))
    }

    /// The tab's label as a question names it: one plain line, shortened in the middle (a
    /// program sets the title and could otherwise make the question read differently).
    fn question_label(&self, tab: &Tab) -> String {
        urlhost::truncate_middle(
            &cleantext::one_line(&Self::tab_label(
                tab,
                self.settings.extras.tab_name_from_host,
            )),
            QUESTION_LABEL_CHARS,
        )
    }

    /// Closes the tabs `ids` without asking.
    fn close_tabs_now(&mut self, ids: &[TabId]) -> Task<Message> {
        let mut tasks = Vec::new();
        for id in ids {
            if let Some(index) = self.tab_index(*id) {
                tasks.push(self.close_tab(index));
            }
        }
        Task::batch(tasks)
    }

    /// Opens the question before closing (Cancel has the focus). It comes over everything:
    /// menus, the tab's name field and the dialogs that take typing close first (the settings
    /// apply what is typed in them). The "Open hosts" dialog, a pane's name field and search
    /// bar and the broadcast input line stay under the question with their text, but without
    /// the keyboard focus, so nothing typed now lands in them (and the Enter that answers
    /// does not send the input line); the answer gives the focus back. A question already open gives way, but protected tabs
    /// whose shell ended stay in the new one: with a shell that ended in a tab too it asks
    /// about all of them at once, else they get their new shell on its answer.
    fn ask_close(&mut self, mut pending: tabmenu::PendingClose) -> Task<Message> {
        self.close_for_card();
        // The snippet card stays under the question with what was typed (like the host dialog).
        let settings = if self.settings_here() {
            self.close_settings()
        } else {
            Task::none()
        };
        let mut ended = self
            .w
            .pending_close
            .take()
            .map(|old| old.ended)
            .unwrap_or_default();
        for id in std::mem::take(&mut pending.ended) {
            if !ended.contains(&id) {
                ended.push(id);
            }
        }
        ended.retain(|id| self.tab_index(*id).is_some());
        if matches!(pending.why, tabmenu::CloseWhy::Ended(_)) {
            pending.why = match ended.as_slice() {
                [id] => tabmenu::CloseWhy::Ended(
                    self.tab_index(*id)
                        .map(|index| self.question_label(&self.w.tabs[index]))
                        .unwrap_or_default(),
                ),
                _ => tabmenu::CloseWhy::EndedMany(ended.len()),
            };
            pending.tabs = ended.clone();
        }
        pending.ended = ended;
        self.w.pending_close = Some(pending);
        // Cancel (the first button) has the focus; Enter keeps everything.
        self.w.confirm_focus = focus::Ring::starting_at(0);
        focus::clear(focus::Scope::CloseConfirm);
        Task::batch([self.release_if_text_focused(), settings])
    }

    fn close_confirm_message(&mut self, answer: tabmenu::CloseMsg) -> Task<Message> {
        let Some(pending) = self.w.pending_close.take() else {
            return Task::none();
        };
        // "Keep your shells running?" (persistent sessions): "Keep running" quits at once, "End
        // all" goes on with the usual questions; Cancel below forgets the answer.
        if matches!(pending.why, tabmenu::CloseWhy::KeepShells) {
            match answer {
                tabmenu::CloseMsg::Keep => {
                    // Another window came while the question was open: closing this one would
                    // no longer end Patina but end its shells. Nothing closes, the shells stay.
                    if !self.window_close_quits() {
                        self.persist.answer = None;
                        self.add_notice(tr("Another window is open now: this window stays open and its shells keep running.").to_owned());
                        return Task::none();
                    }
                    self.persist.answer = Some(persist_app::Answer::Keep);
                    return self.close_window();
                }
                tabmenu::CloseMsg::Confirm => {
                    self.persist.answer = Some(persist_app::Answer::End);
                    return self.request_close_window();
                }
                tabmenu::CloseMsg::Cancel => {}
            }
        }
        if answer != tabmenu::CloseMsg::Confirm {
            // A question on the way to the end was cancelled: the next close asks again.
            self.persist.answer = None;
        }
        // "Quit" with running SSH tunnels: they stop with Patina, nothing asks again.
        if answer == tabmenu::CloseMsg::Confirm
            && (pending.tunnels > 0 || matches!(pending.why, tabmenu::CloseWhy::Tunnels(_)))
        {
            self.tunnels.quit_confirmed = true;
        }
        let closing: &[TabId] = match (answer, &pending.why) {
            (
                tabmenu::CloseMsg::Confirm,
                tabmenu::CloseWhy::Window { .. }
                | tabmenu::CloseWhy::Running(tabmenu::RunScope::Window),
            ) => return self.close_window(),
            (tabmenu::CloseMsg::Confirm, tabmenu::CloseWhy::Tunnels(_))
                if pending.tabs.is_empty() =>
            {
                return self.close_window()
            }
            (tabmenu::CloseMsg::Confirm, _) => &pending.tabs,
            (tabmenu::CloseMsg::Cancel | tabmenu::CloseMsg::Keep, _) => &[],
        };
        // Tabs whose shell ended and that stay get a new shell.
        let mut tasks: Vec<Task<Message>> = pending
            .ended
            .iter()
            .filter(|id| !closing.contains(id))
            .map(|id| self.restart_shell(*id))
            .collect();
        tasks.push(self.close_tabs_now(closing));
        // The answer was for this close only: if Patina did not end with it (another window
        // came meanwhile), a later quit asks again.
        self.tunnels.quit_confirmed = false;
        self.persist.answer = None;
        // A pane of a tab with others (it may have ended meanwhile: then it is gone already).
        if let (tabmenu::CloseMsg::Confirm, Some(id)) = (answer, pending.pane) {
            if let Some((index, handle)) = self.locate(id) {
                let tab = &self.w.tabs[index];
                if tab.protected && tab.panes.len() <= 1 {
                    // The other panes ended meanwhile: closing this one closes the protected
                    // tab, which asks (the question only said "this pane").
                    let tab_id = tab.id;
                    tasks.push(self.close_tabs_checked(vec![tab_id]));
                } else {
                    tasks.push(self.close_pane_now(index, handle));
                }
            }
        }
        // A new question keeps the keys from the fields under it.
        if self.w.pending_close.is_some() {
            return Task::batch(tasks);
        }
        // What had the keys before the question gets them back: the control of the "Open
        // hosts" dialog its focus ring is on, or an open name field, search bar or input line.
        if let Some(dialog) = &self.w.host_dialog {
            tasks.push(dialog.refocus().map(Message::HostDialog));
        } else if let Some(card) = &self.w.snippet_card {
            tasks.push(card.refocus().map(Message::SnippetCard));
        } else if let Some(task) = self.refocus_open_field() {
            tasks.push(task);
        }
        Task::batch(tasks)
    }

    /// Keys while the question is open: Enter and Escape keep everything; Tab moves between
    /// the buttons, Enter and Space press the one with the focus.
    fn close_confirm_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.close_confirm_message(tabmenu::CloseMsg::Cancel);
        }
        match focus::card_key(
            &mut self.w.confirm_focus,
            focus::Scope::CloseConfirm,
            key,
            modifiers,
            (Named::Enter, tabmenu::CloseMsg::Cancel),
        ) {
            Some(message) => self.close_confirm_message(message),
            None => Task::none(),
        }
    }

    /// The shell of the last pane of a protected tab ended and the tab is kept: a new shell
    /// starts in its place (same directory, profile and name, and the broadcast it took part
    /// in). A recording of the old one ends first, as when a pane closes. Only a local shell
    /// is replaced (the focused one, else the tab's first): never a host pane or a console.
    fn restart_shell(&mut self, id: TabId) -> Task<Message> {
        let Some(index) = self.tab_index(id) else {
            return Task::none();
        };
        let tab = &self.w.tabs[index];
        let handle = std::iter::once(tab.focus())
            .chain(tab.panes.iter().map(|(handle, _)| handle))
            .find(|handle| tab.panes.get(*handle).is_some_and(Pane::is_local_shell));
        let Some(handle) = handle else {
            return Task::none();
        };
        self.replace_local_shell(index, handle).1
    }

    /// Starts a new local shell in the place of the pane `handle` of the tab at `index` (same
    /// directory, profile and name, and the broadcast it took part in); a recording of the old
    /// one ends first. The new pane's id (`None` when no shell could start) and the task of
    /// the ended recording.
    fn replace_local_shell(
        &mut self,
        index: usize,
        handle: PaneId,
    ) -> (Option<PaneId>, Task<Message>) {
        let Some(old) = self.w.tabs.get(index).and_then(|tab| tab.panes.get(handle)) else {
            return (None, Task::none());
        };
        let size = grid_size_of(&old.session);
        let cwd = old.session.working_directory();
        let (name, profile) = (old.name.clone(), old.profile.clone());
        let (old_id, ring, excluded) = (old.id, old.ring, old.broadcast_excluded);
        let old_live = old.session.has_process();
        let stopped = if old.session.is_recording() {
            self.stop_recording(old_id)
        } else {
            Task::none()
        };
        // The new shell takes the old one's place: no extra slot under the pane limit.
        self.recovery.replacing = Some(old_live);
        let pane = self.spawn_profile(size, cwd, profile.as_deref(), false, true);
        self.recovery.replacing = None;
        let Some(mut pane) = pane else {
            return (None, stopped);
        };
        pane.name = name;
        pane.broadcast_excluded = excluded;
        let new_id = pane.id;
        if let Some(slot) = self.w.tabs[index].panes.get_mut(handle) {
            *slot = pane;
        }
        self.rules.runtime.pane_closed(old_id);
        if ring.is_some() {
            self.set_ring(&[new_id], ring);
        }
        (Some(new_id), stopped)
    }
}

/// Host groups and broadcast.
impl App {
    /// Text of a tab in the tab strip: its fixed title (group tabs), otherwise the
    /// title of its focused pane, otherwise the shell's name.
    /// `from_host` ("Name tabs after the ssh host"): before the pane's title comes the host its
    /// focused pane is connected to (worked out each time, never stored, so a name the user
    /// gives always wins).
    fn tab_label(tab: &Tab, from_host: bool) -> String {
        tab.name
            .clone()
            .or_else(|| tab.title.clone())
            .or_else(|| Self::tab_title(tab, from_host).map(str::to_owned))
            .unwrap_or_else(fallback_title)
    }

    /// Opens `members` as a group: an even grid of panes per tab, spread over tabs
    /// as `layout` and `per_tab` say. Each member's program is started directly
    /// (no shell); its title becomes the pane name. The tabs are titled
    /// "<name> (1/2)", ... (just "<name>" for a single tab) and share one group id,
    /// so broadcast spans all of them. The first new tab is shown.
    fn open_group(
        &mut self,
        name: String,
        members: Vec<group::Member>,
        per_tab: usize,
        layout: group::Layout,
        broadcast: bool,
    ) -> Task<Message> {
        let plan = group::plan(members.len(), per_tab, layout);
        if plan.is_empty() {
            return Task::none();
        }
        let tag = group::GroupTag {
            id: self.next_group_id,
            name: name.clone(),
        };
        self.next_group_id += 1;
        // The grid of the visible pane, shared out; each canvas reports its real size once drawn.
        let base = self.focused().session.window_size();
        let mut members: Vec<Option<group::Member>> = members.into_iter().map(Some).collect();
        let total = members.len();
        let mut started = 0;
        let mut built = Vec::new();
        // The panes built so far count against the pane limit until their tabs are placed.
        let unplaced = self.recovery.unplaced;
        for indices in &plan {
            let (rows, columns) = group::grid_dims(indices.len());
            let size = GridSize {
                columns: (usize::from(base.num_cols) / columns).max(MIN_COLUMNS),
                lines: (usize::from(base.num_lines) / rows).max(MIN_LINES),
            };
            let panes: Vec<Pane> = indices
                .iter()
                .filter_map(|&index| members.get_mut(index).and_then(Option::take))
                .filter_map(|member| {
                    let pane = self.spawn_member(size, member)?;
                    self.count_unplaced(&pane);
                    Some(pane)
                })
                .collect();
            started += panes.len();
            if let Some(config) = group::grid_shape(panes) {
                built.extend(pages::Panes::from_shape(config, &|pane: &Pane| pane.id));
            }
        }
        // Nothing starts until the tabs are pushed below.
        self.recovery.unplaced = unplaced;
        if started < total {
            self.add_notice(layouts::not_started_text(total - started, total));
        }
        let count = built.len();
        let first = self.w.tabs.len();
        for (index, panes) in built.into_iter().enumerate() {
            let mut tab = self.new_tab_of(panes);
            tab.group = Some(tag.clone());
            tab.title = Some(group::tab_title(&name, index, count));
            self.w.tabs.push(tab);
        }
        if self.w.tabs.len() > first {
            self.select_tab(first);
            if broadcast {
                self.set_broadcast(first, true);
            }
        }
        Task::none()
    }

    /// Opens hosts chosen in the host picker or the "Open hosts" dialog. One host
    /// opens in a new pane beside the focused one; several open as a group called
    /// `name`, with the layout, hosts per tab and broadcast default from the
    /// settings. A non-empty `user` overrides each host's own user. Every host is
    /// validated again by `hosts::command` (invalid ones are skipped with a notice),
    /// ssh/tsh start directly without a shell, and each opened host is recorded in
    /// the history when that source is enabled.
    fn open_hosts(
        &mut self,
        name: String,
        chosen: Vec<hosts::Host>,
        user: Option<String>,
    ) -> Task<Message> {
        self.open_hosts_to(name, chosen, user, Some(Axis::Vertical), false)
    }

    /// [`App::open_hosts`]; a single host opens in a new pane split off along `axis` (`None`:
    /// in a new tab), and `live` protects every new pane as a live host whatever its name.
    fn open_hosts_to(
        &mut self,
        name: String,
        chosen: Vec<hosts::Host>,
        user: Option<String>,
        axis: Option<Axis>,
        live: bool,
    ) -> Task<Message> {
        let user = user
            .as_deref()
            .map(str::trim)
            .filter(|user| !user.is_empty());
        let mut members = Vec::new();
        let mut rejected = 0;
        // mosh or telnet that is not installed: its hint, once.
        let mut missing = None;
        for host in &chosen {
            if let Err(hint) = conntype::require(host.connect) {
                missing = Some(hint);
                continue;
            }
            // The login actually passed: the override, else the host's own user
            // (a user from `~/.ssh/config` is left to ssh, see `hosts::command`).
            let login = match user {
                Some(user) => Some(user.to_owned()),
                None if host.source == hosts::SourceId::SshConfig => None,
                None => host.user.clone(),
            };
            let launch = connection::Launch {
                host: host.name.clone(),
                user: login,
                connect: host.connect,
            };
            let Ok((program, args)) = launch.command() else {
                rejected += 1;
                continue;
            };
            let shown_user = user.map(str::to_owned).or_else(|| host.user.clone());
            let title = match &shown_user {
                Some(shown) => format!("{shown}@{}", host.name),
                None => host.name.clone(),
            };
            let live = live || self.is_live_host(&host.name);
            members.push(group::Member {
                title,
                program,
                args,
                live,
                host: Some(host.name.clone()),
                launch: Some(launch),
            });
            self.record_host(host, shown_user.as_deref());
        }
        if rejected > 0 {
            self.add_notice(skipped_hosts_text(rejected));
        }
        if let Some(hint) = missing {
            self.add_notice(hint);
        }
        if let (1, Some(axis)) = (members.len(), axis) {
            if let Some(member) = members.pop() {
                self.split_with_member(axis, member);
            }
            return Task::none();
        }
        let per_tab = self.settings.hosts.per_tab as usize;
        let layout = match self.settings.hosts.layout {
            config::GroupLayout::Distributed => group::Layout::Distributed,
            config::GroupLayout::SingleTab => group::Layout::SingleTab,
        };
        // A single host in a tab of its own has nobody to broadcast to.
        let broadcast = self.settings.broadcast.groups_default && members.len() > 1;
        self.open_group(name, members, per_tab, layout, broadcast)
    }

    /// Adds an opened host to the history (if the history source is enabled).
    fn record_host(&self, host: &hosts::Host, user: Option<&str>) {
        if !self.settings.hosts.history {
            return;
        }
        let Some(path) = hosts::history::default_path() else {
            return;
        };
        if let Err(err) = hosts::history::record(&path, &host.name, user, host.connect) {
            eprintln!("Could not update the host history: {err}");
        }
    }

    /// Splits the focused pane and starts `member` in the new half.
    fn split_with_member(&mut self, axis: Axis, member: group::Member) {
        let size = half_grid(&self.focused().session, axis);
        let Some(pane) = self.spawn_member(size, member) else {
            return;
        };
        self.split_in(axis, pane);
    }

    /// Starts one group member in a fresh pane.
    fn spawn_member(&mut self, size: GridSize, member: group::Member) -> Option<Pane> {
        // Its shared connection may have died with the network: the pane waits disconnected
        // for that connection's stop, then connects (see `sshmux_app.rs`).
        if let Some(launch) = member
            .launch
            .clone()
            .filter(|launch| self.joins_suspect(launch))
        {
            let mut pane = self.spawn_disconnected(size, launch, Some(member.title))?;
            pane.live = member.live;
            pane.note = self.note_for(member.host.as_deref());
            pane.info = self.host_info_card(member.host.as_deref());
            pane.host = member.host;
            self.connect_after_stop(pane.id);
            return Some(pane);
        }
        // Telnet waits for the user's Connect (it is unencrypted); a serial console connects
        // through `connect_pane` too (see `serial_app.rs`).
        if let Some(launch) = member.launch.clone().filter(|launch| {
            launch.connect.unencrypted() || launch.connect == hosts::Connect::Serial
        }) {
            let serial = launch.connect == hosts::Connect::Serial;
            let mut pane = self.spawn_disconnected(size, launch, Some(member.title))?;
            pane.live = member.live;
            if serial {
                self.connect_after_stop(pane.id);
            }
            return Some(pane);
        }
        let (program, shared) = match &member.launch {
            Some(launch) => self.host_shell(launch, member.program, member.args),
            None => (Shell::new(member.program, member.args), false),
        };
        let mut pane = self.spawn_pane_with(size, None, Some(program))?;
        pane.shared = shared;
        pane.name = panename::sanitize_name(&member.title);
        pane.launched = true;
        pane.live = member.live;
        pane.note = self.note_for(member.host.as_deref());
        pane.info = self.host_info_card(member.host.as_deref());
        pane.host = member.host;
        pane.launch = member.launch;
        if pane.launch.is_some() {
            // Handled after this message, when the pane is in its tab.
            self.rules.queue(rules_app::Queued::Connection {
                pane: pane.id,
                event: rules::ConnEvent::Opened,
                facts: None,
            });
        }
        Some(pane)
    }

    /// Indices of the tabs a broadcast in tab `index` spans: all tabs of its group,
    /// or the tab alone.
    fn scope_tabs(&self, index: usize) -> Vec<usize> {
        self.w.scope_tabs(index)
    }

    /// Keyboard input (encoded keys, word editing actions) for the focused pane;
    /// while its tab broadcasts it goes to every participating pane.
    fn write_input(&mut self, bytes: Vec<u8>) -> Task<Message> {
        self.share_typed();
        let source = self.focused().id;
        self.broadcast_send(bytes, Origin::Typed(source))
    }

    /// The single way input reaches the shells: every typed key, every paste and
    /// every line of the broadcast input line passes through here, with broadcast
    /// on or off (then the only target is the source pane). `bytes` are the bytes
    /// to send; for `Origin::Paste` they are the pasted text, prepared per target
    /// for its terminal mode.
    ///
    /// The live host guard sits here: if a dangerous command (see
    /// `guard::dangerous`) would run on a live target, the whole input is held
    /// back and the confirmation opens instead (see `guard_hold`). Input that
    /// arrives while the confirmation is open is dropped, also from another window
    /// for the panes it holds back.
    fn broadcast_send(&mut self, bytes: Vec<u8>, origin: Origin) -> Task<Message> {
        self.send_input(&bytes, origin);
        Task::none()
    }

    /// [`App::broadcast_send`]; whether the input went out (it was not held back or dropped).
    fn send_input(&mut self, bytes: &[u8], origin: Origin) -> bool {
        let targets = self.input_targets(origin);
        self.send_input_to(&targets, bytes, origin)
    }

    /// [`App::send_input`] to the given panes (those a confirmed question named).
    fn send_input_to(&mut self, targets: &[PaneId], bytes: &[u8], origin: Origin) -> bool {
        if self.w.pending_run.is_some() {
            return false;
        }
        if self.held_elsewhere(targets) || self.guard_hold(targets, bytes, origin) {
            return false;
        }
        self.deliver(targets, bytes, origin);
        true
    }

    /// Writes input to the given panes (in any window), without any checks. Each pane's line
    /// buffer is fed with exactly the bytes written to it.
    fn deliver(&mut self, targets: &[PaneId], bytes: &[u8], origin: Origin) {
        let reached = self.deliver_with(targets, bytes, origin, None);
        self.runbook_delivered(&reached, bytes, origin);
    }

    /// [`App::deliver`]; with `stroke` (a typed key, see `kitty_app.rs`) each pane whose program
    /// asked for the kitty keyboard protocol gets that encoding instead of `bytes`, while its
    /// line buffer is fed `bytes` (the classic encoding). The panes the key was written to.
    fn deliver_with(
        &mut self,
        targets: &[PaneId],
        bytes: &[u8],
        origin: Origin,
        stroke: Option<&kitty_keys::Stroke>,
    ) -> Vec<PaneId> {
        let mut typed = Vec::new();
        let input_line = matches!(origin, Origin::InputLine(_));
        let editor = matches!(origin, Origin::Editor(_));
        // Enter at a prompt without marks starts watching for the command's end.
        let watch_prompts =
            self.settings.notifications.enabled && self.settings.terminal.highlight_user_host;
        let now = Instant::now();
        // A line for a password prompt is the password: it is neither compared nor kept.
        let secret = (input_line || editor) && self.waits_for_secret(targets);
        // The comparison of the outputs starts before anything is written.
        if input_line && !secret {
            self.start_compare(targets, bytes, origin);
        }
        let mut reached = Vec::new();
        // A key the classic bytes read as another (see `kitty_app::remapped`).
        let remapped = stroke.is_some_and(kitty_app::remapped);
        // Text a rule, runbook, snippet or plugin sends that runs (Enter, or a line break in
        // it) into a shell without bracketed paste: a tab would complete and join words (it
        // goes as a space, as "Run again" does), and a line editor in a C locale may read
        // bytes above 127 as Meta keys that edit the line (nothing goes; `held_back`).
        let runs_unseen = match origin {
            Origin::Snippet(_, enter) | Origin::Plugin(_, enter) => {
                enter || bytes.contains(&b'\n') || bytes.contains(&b'\r')
            }
            _ => false,
        };
        let mut held_back = false;
        for id in targets {
            let Some(pane) = self
                .any_pane_mut(*id)
                .filter(|pane| pane.status.is_running())
            else {
                continue;
            };
            let unbracketed = runs_unseen
                && !pane
                    .session
                    .mode()
                    .contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
            if unbracketed && !bytes.is_ascii() {
                held_back = true;
                continue;
            }
            let kitty = match (origin, stroke) {
                (Origin::Typed(_), Some(stroke)) => {
                    match kitty_keys::encode(stroke, pane.session.mode()) {
                        kitty_keys::Encoded::Legacy if bytes.is_empty() => continue,
                        kitty_keys::Encoded::Legacy => None,
                        kitty_keys::Encoded::Bytes(kitty) => Some(kitty),
                        kitty_keys::Encoded::Nothing => continue,
                    }
                }
                _ => None,
            };
            typed.push(*id);
            if let (true, Some(kitty)) = (bytes.is_empty(), &kitty) {
                // A key that means nothing on a command line (Shift alone, a lock key): only
                // the program that asked for it gets it; the selection and the view stay.
                pane.session.write(kitty.clone());
                continue;
            }
            if input_line || editor {
                reached.push(*id);
            }
            pane.clear_block_selection();
            let data = match origin {
                Origin::Paste(_) => {
                    keys::prepare_paste(&String::from_utf8_lossy(bytes), pane.session.mode())
                }
                // The text is pasted (bracketed if the program asked for it); Enter follows outside of it.
                Origin::Snippet(_, enter) | Origin::Plugin(_, enter) => {
                    let mut text = String::from_utf8_lossy(bytes);
                    if unbracketed {
                        text = text.replace('\t', " ").into();
                    }
                    let mut data = keys::prepare_paste(&text, pane.session.mode());
                    if enter {
                        data.push(b'\r');
                    }
                    data
                }
                Origin::Typed(_) => {
                    pane.session.clear_selection();
                    bytes.to_vec()
                }
                Origin::InputLine(_) => bytes.to_vec(),
                // The editor's text as a paste, then Enter (as a snippet with "Send Enter").
                Origin::Editor(_) => {
                    editor::submit_bytes(&String::from_utf8_lossy(bytes), pane.session.mode())
                }
            };
            // A full-screen program (vim, less) is not a shell prompt: its keys
            // say nothing about the next command line.
            if pane
                .session
                .mode()
                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
            {
                pane.line.reset();
            } else if remapped && kitty.is_some() {
                // The program got the layout's own key and may not take it as the classic
                // bytes say (Ctrl+С is not Ctrl+C to it, Ctrl+Ь not Enter): the line is no
                // longer known, but its text stays for the check of the next Enter.
                pane.line.mark_uncertain();
            } else {
                let uncertain = pane.line.uncertain();
                let submitted = pane.line.feed(&data);
                if data.iter().any(|byte| matches!(byte, b'\r' | b'\n')) {
                    pane.enter_pressed(submitted.as_deref(), uncertain, watch_prompts, now);
                }
            }
            pane.session.scroll_to_bottom();
            pane.session.write(kitty.unwrap_or(data));
            pane.cache.clear();
            pane.agent_typed(now);
        }
        if held_back {
            self.show_toast(
                tr("Not sent: the text holds letters beyond ASCII, and the shell does not take pasted text as it is (no bracketed paste), so it might read them as editing keys.")
                    .to_owned(),
            );
        }
        // The input line's commands go into the broadcast history once they really went out.
        if input_line && !secret {
            self.remember_command(&reached, bytes);
        }
        // The editor's commands go into the input history of the pane they were typed in.
        if let Origin::Editor(source) = origin {
            if !secret && !reached.is_empty() {
                self.editor_remember(source, &String::from_utf8_lossy(bytes));
            }
        }
        typed
    }

    /// How a question names a pane: its host, else its name, else `#id`.
    fn pane_label(pane: &Pane) -> String {
        pane.host
            .clone()
            .or_else(|| pane.name.clone())
            .unwrap_or_else(|| format!("#{}", pane.id))
    }

    /// A pane in any tab, by ID.
    fn pane_by_id(&self, id: PaneId) -> Option<&Pane> {
        self.w.pane_by_id(id)
    }

    /// What would make `bytes` from `origin` need a confirmation: a dangerous
    /// command that some live pane among `targets` would run. Each live pane is
    /// checked with its own line buffer (typing may have reached the panes
    /// differently before):
    ///
    /// - typed keys: the line the buffer says Enter submits (`peek`), also when
    ///   the buffer is uncertain (then only the known part counts);
    /// - the input line: its text itself (reliable), and the pane's line with it;
    /// - a paste: the pane's line followed by the pasted lines up to the last
    ///   line break (text after it does not run until Enter, which is checked then).
    ///
    /// Panes the guard does not count as live (see `guard_live`: the same panes Patina shows
    /// as live), and panes showing a full-screen program, never ask.
    fn live_warning(
        &self,
        targets: &[PaneId],
        bytes: &[u8],
        origin: Origin,
    ) -> Option<guard::LiveWarning> {
        let rules = &self.settings.broadcast.confirm_commands;
        if rules.is_empty() {
            return None;
        }
        let text = String::from_utf8_lossy(bytes);
        let mut found: Option<(String, String)> = None;
        let mut hosts = Vec::new();
        let mut uncertain = false;
        for id in targets {
            let Some(pane) = self.any_pane(*id) else {
                continue;
            };
            if pane
                .session
                .mode()
                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
            {
                continue;
            }
            let mut candidates = Vec::new();
            match origin {
                Origin::Typed(_) => candidates.extend(pane.line.peek(bytes)),
                Origin::InputLine(_) => {
                    candidates.push(text.trim_end_matches('\r').to_owned());
                    candidates.extend(pane.line.peek(bytes));
                }
                Origin::Paste(_) => {
                    let complete = guard::pasted_complete_lines(&text);
                    if !complete.is_empty() {
                        candidates.push(format!("{}{complete}", pane.line.line()));
                    }
                }
                // The input editor's text runs with its Enter, like a snippet that sends Enter.
                Origin::Editor(_) => {
                    let full = format!("{text}\n");
                    let complete = guard::pasted_complete_lines(&full);
                    candidates.push(format!("{}{complete}", pane.line.line()));
                }
                // A snippet counts like a paste that ends with a line break when it sends Enter.
                // (Plugin text is always confirmed for live panes before it gets here.)
                Origin::Snippet(_, enter) | Origin::Plugin(_, enter) => {
                    let full = if enter {
                        format!("{text}\n")
                    } else {
                        text.to_string()
                    };
                    let complete = guard::pasted_complete_lines(&full);
                    if !complete.is_empty() {
                        candidates.push(format!("{}{complete}", pane.line.line()));
                    }
                }
            }
            let Some(hit) = candidates
                .iter()
                .find_map(|line| guard::dangerous_line(line, rules))
            else {
                continue;
            };
            // Checked after the command: it may read the pane's processes.
            if !self.guard_live(pane) {
                continue;
            }
            found.get_or_insert(hit);
            uncertain |= pane.line.uncertain() && !matches!(origin, Origin::InputLine(_));
            hosts.push(Self::pane_label(pane));
        }
        let (line, rule) = found?;
        Some(guard::LiveWarning {
            line,
            rule,
            hosts,
            uncertain,
            plugin: None,
            from_rule: None,
            after_rule: None,
        })
    }

    /// Holds the input back and opens the live host confirmation if it needs
    /// one (see `live_warning`). Returns whether it did.
    fn guard_hold(&mut self, targets: &[PaneId], bytes: &[u8], origin: Origin) -> bool {
        let Some(warning) = self.live_warning(targets, bytes, origin) else {
            return false;
        };
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.pending_run = Some(guard::PendingRun {
            origin,
            bytes: bytes.to_vec(),
            targets: targets.to_vec(),
            warning,
        });
        // Cancel (the first button) has the focus; Enter keeps cancelling.
        self.w.confirm_focus = focus::Ring::starting_at(0);
        focus::clear(focus::Scope::RunConfirm);
        true
    }

    /// Keys while the live host confirmation is open. Cancel is the safe
    /// default: Enter and Escape cancel; only Ctrl+Enter (or the button) runs.
    fn run_confirmation_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        match key {
            Key::Named(Named::Enter) if modifiers.control() => self.guard_message(guard::Msg::Run),
            Key::Named(Named::Escape) => self.guard_message(guard::Msg::Cancel),
            // Tab moves between the buttons; Enter and Space press the one with the focus
            // (Cancel until Tab moves it).
            _ => match focus::card_key(
                &mut self.w.confirm_focus,
                focus::Scope::RunConfirm,
                key,
                modifiers,
                (Named::Enter, guard::Msg::Cancel),
            ) {
                Some(message) => self.guard_message(message),
                None => Task::none(),
            },
        }
    }

    /// Opens a web address with the opener (the browser). The address was checked by
    /// `links::validate_link`; a failure is logged without the address.
    fn open_link(&mut self, url: &str) {
        if let Err(err) = (self.link_opener)(url) {
            log::warn!("could not open a link: {err}");
        }
    }

    /// Ctrl+click on a link: opens it, asks first or does nothing, as
    /// `hyperlinks::decide_link` says. `text` is what the link's cells show, `word` the
    /// visible word it is part of (for a plain URL all three are the URL), `cut` whether the
    /// link goes on beyond what was read, `local` whether the pane shows this computer
    /// (`file://` links only open there).
    fn open_hyperlink(&mut self, text: &str, word: &str, uri: &str, cut: bool, local: bool) {
        match hyperlinks::decide_link(text, word, uri, cut) {
            hyperlinks::Verdict::Open => self.open_link(uri),
            hyperlinks::Verdict::Ask(hyperlinks::Why::File) if !local => {
                self.show_toast(tr("File links only open in local panes.").to_owned());
            }
            // By its name only: the file system is not touched before the answer.
            hyperlinks::Verdict::Ask(hyperlinks::Why::File) if !links::file_type_may_open(uri) => {
                self.show_toast(
                    tr("Programs and launchers are not opened from file links.").to_owned(),
                );
            }
            hyperlinks::Verdict::Ask(why) => {
                self.w.menu = None;
                self.w.profile_menu = None;
                self.w.link_confirm = Some(linkcard::Pending::new(word, uri, why));
                // Cancel (the first button) has the focus; Enter keeps cancelling.
                self.w.confirm_focus = focus::Ring::starting_at(0);
                focus::clear(focus::Scope::LinkConfirm);
            }
            hyperlinks::Verdict::Ignore => {
                log::debug!("a link was ignored (a scheme that is never opened, or not valid)")
            }
        }
    }

    /// Keys while the link question is open: Enter and Escape cancel; Tab moves between
    /// the buttons, Enter and Space press the one with the focus.
    fn link_confirmation_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.link_card_message(linkcard::Msg::Cancel);
        }
        match focus::card_key(
            &mut self.w.confirm_focus,
            focus::Scope::LinkConfirm,
            key,
            modifiers,
            (Named::Enter, linkcard::Msg::Cancel),
        ) {
            Some(message) => self.link_card_message(message),
            None => Task::none(),
        }
    }

    /// The answer to the link question.
    fn link_card_message(&mut self, message: linkcard::Msg) -> Task<Message> {
        let Some(pending) = self.w.link_confirm.take() else {
            return Task::none();
        };
        focus::clear(focus::Scope::LinkConfirm);
        if message == linkcard::Msg::Open {
            // The target is checked once more on its way out (`links::open` does it too).
            if !hyperlinks::accept(&pending.uri) {
                return Task::none();
            }
            if links::classify(&pending.uri) == Ok(links::Kind::File) {
                // The check for a program looks at the file, which can mount a network folder
                // or hang on a dead mount: it runs on a background thread, after the answer.
                let opener = self.link_opener;
                let key = self.w.key;
                let uri = pending.uri;
                return Task::perform(
                    updater::blocking(move || links::open_file(&uri, opener)),
                    move |outcome| {
                        let outcome = outcome.unwrap_or(links::FileOpen::Failed);
                        Message::For(key, Box::new(Message::FileLinkOpened(outcome)))
                    },
                );
            }
            self.open_link(&pending.uri);
        }
        Task::none()
    }

    /// The end of opening a confirmed `file://` link (`link_card_message`).
    fn file_link_opened(&mut self, outcome: links::FileOpen) {
        if outcome == links::FileOpen::Refused {
            self.show_toast(
                tr("Programs and launchers are not opened from file links.").to_owned(),
            );
        }
    }

    /// Answer of the live host confirmation. "Run" sends the held input to the
    /// panes it was going to; "Cancel" drops all of it. For typing that is the
    /// key with the Enter, so the command stays unsent on the shell's line; the
    /// input line keeps its text.
    ///
    /// Other windows stay usable while the question is open: if one of its panes has left the
    /// broadcast meanwhile (taken out, the broadcast stopped), the question no longer says
    /// where the input would go, and "Run" cancels with a hint instead.
    fn guard_message(&mut self, message: guard::Msg) -> Task<Message> {
        let Some(pending) = self.w.pending_run.take() else {
            return Task::none();
        };
        let mut run = message == guard::Msg::Run;
        if run && self.targets_left(&pending) {
            run = false;
            self.show_toast(
                tr("The broadcast changed while the question was open; nothing was sent.")
                    .to_owned(),
            );
        }
        if pending.warning.from_rule.is_some() || pending.warning.after_rule.is_some() {
            return self.rule_answered(pending, run);
        }
        if run {
            self.deliver(&pending.targets, &pending.bytes, pending.origin);
        }
        // The input editor keeps its text when the command was not sent.
        if let Origin::Editor(pane) = pending.origin {
            if run {
                self.editor_sent(pane);
            }
            return self.editor_refocus(pane);
        }
        let Origin::InputLine(tab) = pending.origin else {
            return Task::none();
        };
        let Some(line) = self
            .tab_index(tab)
            .and_then(|index| self.w.tabs[index].input_line.as_mut())
        else {
            return Task::none();
        };
        if run {
            line.value.clear();
        }
        let id = line.id.clone();
        if self.tab().id != tab {
            return Task::none();
        }
        self.w.input_line_focused = true;
        iced::widget::operation::focus(id)
    }

    /// Whether a running pane the held input was going to would no longer get input from its
    /// origin now (see `guard_message`). Panes that ended meanwhile do not count: nothing is
    /// written to them anyway.
    fn targets_left(&self, pending: &guard::PendingRun) -> bool {
        self.left_input(&pending.targets, pending.origin)
    }

    /// Whether a running pane of `targets` would no longer get input from `origin` now.
    fn left_input(&self, targets: &[PaneId], origin: Origin) -> bool {
        let now = self.input_targets(origin);
        targets.iter().any(|id| {
            !now.contains(id)
                && self
                    .any_pane(*id)
                    .is_some_and(|pane| pane.status.is_running())
        })
    }

    /// Evaluates `live` again for every pane with a host, after the live
    /// pattern may have changed. A pane that becomes live gets its label strip.
    fn reevaluate_live(&mut self) {
        let pattern = self.settings.broadcast.live_pattern.clone();
        let tagged = self.inventory.live_names();
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (maximised, pane) in tab.panes_mut_flagged() {
                let Some(host) = pane.host.as_deref() else {
                    continue;
                };
                let live = guard::is_live(host, &pattern)
                    || tagged.contains(&hosts::comparable_host(host));
                if live != pane.live {
                    pane.change_strip(maximised, metrics, |pane| pane.live = live);
                }
            }
        }
    }

    /// Follows the setting for the prompt's `user@host`: switched off, every pane forgets what
    /// its prompts showed (and loses the header row if nothing else needs it); on, every pane
    /// looks at its prompt right away. The prompts' names are drawn again either way (the live
    /// pattern decides their colour).
    fn apply_user_host(&mut self) {
        let enabled = self.settings.terminal.highlight_user_host;
        let metrics = self.metrics;
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            let maximised = tab.panes.maximized();
            for (handle, pane) in tab.panes.iter_mut() {
                let shown = maximised == Some(handle);
                if pane.prompt.has_tints() {
                    pane.cache.clear();
                }
                if enabled {
                    pane.follow_prompt(shown, metrics);
                } else {
                    let had_strip = pane.has_strip(shown);
                    pane.prompt.clear();
                    pane.done_watch = None;
                    pane.blocks.estimating = false;
                    if had_strip != pane.has_strip(shown) {
                        pane.strip_changed(had_strip, shown, metrics);
                    }
                }
            }
        }
    }

    /// Pastes `text` into `source` (and, while broadcasting, every participating
    /// pane). Text with a line break bound for several panes waits for confirmation.
    /// A dangerous command for a live host asks instead, in one dialog that also
    /// names the panes (see `guard::confirm_dialog`).
    fn paste(&mut self, source: PaneId, text: String) -> Task<Message> {
        self.paste_with(source, text, None)
    }

    /// The path of a paste, also for a snippet (`snippet`: `Some(send_enter)`): the targets
    /// (broadcast), the live host guard, the multi-line question, then the delivery.
    fn paste_with(&mut self, source: PaneId, text: String, snippet: Option<bool>) -> Task<Message> {
        if self.w.pending_run.is_some() {
            return Task::none();
        }
        // Cleaned first: the live-host guard and the confirmation see what is really sent.
        // Snippets are the user's own text and are not cleaned; the control characters a
        // paste never sends (`keys::prepare_paste`) go from both, so a hidden one inside a
        // command name ("r\u{1}m") cannot get it past the guard.
        let text = if snippet.is_none() {
            self.clean_pasted(text)
        } else {
            text
        };
        let text: String = text
            .chars()
            .filter(|&c| !keys::dropped_from_paste(c))
            .collect();
        let origin = match snippet {
            Some(enter) => Origin::Snippet(source, enter),
            None => Origin::Paste(source),
        };
        let targets = self.input_targets(origin);
        if self.held_elsewhere(&targets) || self.guard_hold(&targets, text.as_bytes(), origin) {
            return Task::none();
        }
        let pending = crate::modules::broadcast::ring::PendingPaste {
            source,
            text,
            targets,
            snippet,
            editor: false,
        };
        if crate::modules::broadcast::ring::needs_confirmation(
            &pending.effective_text(),
            pending.panes(),
        ) {
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.pending_paste = Some(pending);
            // Paste (the second button) has the focus; Enter keeps pasting.
            self.w.confirm_focus = focus::Ring::starting_at(1);
            focus::clear(focus::Scope::PasteConfirm);
            return Task::none();
        }
        self.broadcast_send(pending.text.into_bytes(), origin)
    }

    /// Keys while the paste confirmation is open: Enter pastes, Escape cancels.
    fn paste_confirmation_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        match key {
            Key::Named(Named::Escape) => {
                self.broadcast_message(crate::modules::broadcast::ring::Msg::CancelPaste)
            }
            // Tab moves between the buttons; Enter and Space press the one with the focus
            // (Paste until Tab moves it).
            _ => match focus::card_key(
                &mut self.w.confirm_focus,
                focus::Scope::PasteConfirm,
                key,
                modifiers,
                (
                    Named::Enter,
                    crate::modules::broadcast::ring::Msg::ConfirmPaste,
                ),
            ) {
                Some(message) => self.broadcast_message(message),
                None => Task::none(),
            },
        }
    }

    /// Opens or closes the input line of the visible tab. Opening it turns
    /// broadcast on, since the line only sends to participating panes.
    fn toggle_input_line(&mut self) -> Task<Message> {
        if self.tab_mut().input_line.take().is_some() {
            self.w.input_line_focused = false;
            return Task::none();
        }
        if !self.tab().broadcasting() {
            self.set_broadcast(self.w.active, true);
        }
        let line = crate::modules::broadcast::ring::InputLine::new();
        let id = line.id.clone();
        self.tab_mut().input_line = Some(line);
        self.w.input_line_focused = true;
        iced::widget::operation::focus(id)
    }

    /// Excludes a pane from its broadcast or includes it again.
    fn toggle_excluded(&mut self, id: PaneId) {
        if let Some(pane) = self.any_pane_mut(id) {
            pane.broadcast_excluded = !pane.broadcast_excluded;
            pane.cache.clear();
        }
    }

    fn broadcast_message(
        &mut self,
        message: crate::modules::broadcast::ring::Msg,
    ) -> Task<Message> {
        match message {
            crate::modules::broadcast::ring::Msg::TogglePane(id) => self.toggle_excluded(id),
            crate::modules::broadcast::ring::Msg::ShowResult => return self.show_result(None),
            // The field keeps its text while the live host confirmation or the question before
            // closing tabs is open (the Enter that answers the question never sends the line),
            // and while the broadcast menu has the keys (its Enter chooses a row).
            crate::modules::broadcast::ring::Msg::Input(_)
            | crate::modules::broadcast::ring::Msg::Submit
                if self.w.pending_run.is_some()
                    || self.w.pending_close.is_some()
                    || self.w.pending_group.is_some()
                    || self.w.broadcast_menu.is_some() => {}
            crate::modules::broadcast::ring::Msg::Input(value) => {
                self.w.input_line_focused = true;
                if let Some(line) = self.tab_mut().input_line.as_mut() {
                    line.value = value;
                }
            }
            crate::modules::broadcast::ring::Msg::Submit => {
                self.w.input_line_focused = true;
                let tab = self.tab_mut();
                let id = tab.id;
                let Some(line) = tab.input_line.as_mut() else {
                    return Task::none();
                };
                let bytes = crate::modules::broadcast::ring::input_line_bytes(&line.value);
                // No pane takes it (all left out, their connections ended): the text stays.
                if self.input_targets(Origin::InputLine(id)).is_empty() {
                    self.show_toast(
                        tr("No pane receives this input: the text stays in the line.").to_owned(),
                    );
                    return Task::none();
                }
                // Held back for confirmation (the text stays until "Run") or by a question in
                // another window (it stays to be sent again): only sent text leaves the line.
                if self.send_input(&bytes, Origin::InputLine(id)) {
                    if let Some(line) = self.tab_mut().input_line.as_mut() {
                        line.value.clear();
                    }
                }
                return Task::none();
            }
            // "Paste" sends to the panes the question counted, never to others. If one of them
            // has left the broadcast meanwhile, the question no longer says where the text would
            // go: nothing is sent (as for the live host confirmation, `guard_message`).
            crate::modules::broadcast::ring::Msg::ConfirmPaste => {
                if let Some(pending) = self.w.pending_paste.take() {
                    let origin = match (pending.editor, pending.snippet) {
                        (true, _) => Origin::Editor(pending.source),
                        (false, Some(enter)) => Origin::Snippet(pending.source, enter),
                        (false, None) => Origin::Paste(pending.source),
                    };
                    let left = self.left_input(&pending.targets, origin);
                    if left {
                        self.show_toast(
                            tr("The broadcast changed while the question was open; nothing was sent.")
                                .to_owned(),
                        );
                    }
                    // The input editor's text: sent with its checks, the field cleared once it went out.
                    if pending.editor {
                        let source = pending.source;
                        if !left
                            && self.send_input_to(&pending.targets, pending.text.as_bytes(), origin)
                        {
                            self.editor_sent(source);
                        }
                        return self.editor_refocus(source);
                    }
                    if !left {
                        self.send_input_to(&pending.targets, pending.text.as_bytes(), origin);
                    }
                }
            }
            crate::modules::broadcast::ring::Msg::CancelPaste => self.w.pending_paste = None,
        }
        Task::none()
    }
}

/// Panes started for a host: the end of their connection, reconnecting, and
/// panes that wait to be connected.
impl App {
    /// The program for a host launch: `program` and `args` as `Launch::command`
    /// built and validated them. Tests start `launch_program` instead (after the
    /// same validation), so they never reach the network.
    fn launch_shell(&self, program: String, args: Vec<String>) -> Shell {
        #[cfg(test)]
        if let Some(shell) = &self.launch_program {
            return shell.clone();
        }
        Shell::new(program, args)
    }

    /// The process of a pane ended. A shell pane closes. A pane started for a
    /// host stays open with its output (status `Ended`) when
    /// `hosts.keep_ended_connections` is on, otherwise it closes like a shell.
    /// The exit code comes with alacritty's `ChildExit`; the plain `Exit` that
    /// follows it changes nothing.
    fn pane_exited(&mut self, index: usize, handle: PaneId, code: Option<i32>) -> Task<Message> {
        let keep = self.settings.hosts.keep_ended_connections;
        // The last pane of a protected tab: the tab does not just close.
        let last_protected = self.w.tabs[index].protected && self.w.tabs[index].panes.len() == 1;
        let tab_id = self.w.tabs[index].id;
        let tab_name = self.question_label(&self.w.tabs[index]);
        let group = self.w.tabs[index]
            .group
            .as_ref()
            .map(|tag| (tag.id, tag.name.clone()));
        // Rules learn of the end of a connection with what is known of the pane now (it may
        // close with it).
        let rule_facts = self
            .rules
            .engine
            .wants_connections()
            .then(|| {
                let tab = &self.w.tabs[index];
                let pane = tab.panes.get(handle).filter(|pane| pane.launch.is_some())?;
                Some((pane.id, self.rule_facts(tab, pane)))
            })
            .flatten();
        let Some(pane) = self.w.tabs[index].panes.get_mut(handle) else {
            return Task::none();
        };
        // A tmux pane whose port went (tmux moved it, or its connection is gone) stays, ended.
        if pane.tmux.is_some() {
            pane.status = connection::Status::Ended { code: None };
            pane.cache.clear();
            return Task::none();
        }
        if let Some(launch) = &pane.launch {
            // Late news from a session a reconnect has replaced: the current one still runs.
            let Some(recorded) = pane.session.exit() else {
                return Task::none();
            };
            if !pane.status.is_running() {
                // The plain `Exit` after `ChildExit` comes when the last output has been read:
                // now it is all in the recording, which ends with it, and in the failure.
                let id = pane.id;
                if matches!(pane.status, connection::Status::Ended { code } if code != Some(0)) {
                    let tail = pane.session.tail_lines(failures::TAIL_LINES);
                    self.failures.refresh_tail(id, failures::clean_tail(tail));
                }
                return if pane.session.is_recording() {
                    self.stop_recording(id)
                } else {
                    Task::none()
                };
            }
            let code = code.or(recorded);
            if let Some((id, facts)) = rule_facts {
                let event = if failures::End::from_code(code).is_some() {
                    rules::ConnEvent::Failed
                } else {
                    rules::ConnEvent::Closed
                };
                self.rules.queue(rules_app::Queued::Connection {
                    pane: id,
                    event,
                    facts: Some(facts),
                });
            }
            // Kept or not, a connection that failed is listed (with what it showed last).
            if let Some(end) = failures::End::from_code(code) {
                let tail = pane.session.tail_lines(failures::TAIL_LINES);
                self.failures.record(failures::Failure {
                    at: clock::now_secs(),
                    pane: pane.id,
                    target: hosts::printable(&launch.title()),
                    end,
                    tail: failures::clean_tail(tail),
                    group,
                });
            }
            // A protected tab keeps its last host pane like this too (it can connect again).
            if keep || last_protected {
                pane.status = connection::Status::Ended { code };
                pane.line.reset();
                pane.cache.clear();
                // The recording goes on until the `Exit` that follows: the event loop reads
                // what the process printed last after it has reported the exit code.
                return Task::none();
            }
        }
        if last_protected {
            // Asked once: the plain `Exit` after `ChildExit` changes nothing.
            if self
                .w
                .pending_close
                .as_ref()
                .is_some_and(|pending| pending.ended.contains(&tab_id))
            {
                return Task::none();
            }
            let mut pending =
                tabmenu::PendingClose::new(vec![tab_id], tabmenu::CloseWhy::Ended(tab_name));
            pending.ended = vec![tab_id];
            return self.ask_close(pending);
        }
        self.close_ended_pane(index, handle)
    }

    /// Keys of the focused pane while it is not running (see `connection::key_command`).
    fn connection_key(
        &mut self,
        status: connection::Status,
        key: &Key,
        modifiers: Modifiers,
    ) -> Task<Message> {
        // The console of a tunnel that failed: R starts the tunnel again.
        if let Some(name) = self.focused().tunnel.clone() {
            return self.tunnel_console_key(&name, status, key, modifiers);
        }
        let id = self.focused().id;
        match connection::key_command(status, key, modifiers) {
            connection::KeyCommand::Reconnect | connection::KeyCommand::Connect => {
                self.connect_pane(id)
            }
            connection::KeyCommand::Close => self.close_pane(self.tab().focus()),
            connection::KeyCommand::Nothing => Task::none(),
        }
    }

    fn connection_message(&mut self, message: connection::Msg) -> Task<Message> {
        match message {
            connection::Msg::Reconnect(id) | connection::Msg::Connect(id) => self.connect_pane(id),
            // Only on a click: the old connection ends, a new one starts in the pane (a shared
            // one stops taking new panes first, see `sshmux_app.rs`).
            connection::Msg::ReconnectRunning(id) => self.reconnect_running(id),
            connection::Msg::Dismiss(id) => {
                if let Some(pane) = self.any_pane_mut(id) {
                    pane.net_warning = None;
                    pane.cache.clear();
                }
                Task::none()
            }
            connection::Msg::Close(id) => match self.locate(id) {
                Some((index, handle))
                    if self
                        .pane_by_id(id)
                        .is_some_and(|pane| !pane.status.is_running()) =>
                {
                    self.close_pane_at(index, handle)
                }
                _ => Task::none(),
            },
            connection::Msg::ConnectAll(id) => match self.locate(id) {
                Some((index, _)) => self.connect_group(index),
                None => Task::none(),
            },
        }
    }

    /// (Re)starts the launch of a pane that is ended or disconnected, in place: a
    /// new session with the pane's current grid size replaces the old one. The
    /// pane keeps its id, name, live flag, broadcast exclusion and place in the
    /// grid; its line buffer, search and shell title start afresh. The command
    /// is built and validated again from the launch (`hosts::command`). If it
    /// cannot start, a notice says so and the pane stays as it was.
    fn connect_pane(&mut self, id: PaneId) -> Task<Message> {
        self.connect_pane_as(id, false)
    }

    /// [`Self::connect_pane`]; `forced`: also a pane that still runs (its connection may be
    /// broken after a network loss): the old session ends when the new one takes its place.
    fn connect_pane_as(&mut self, id: PaneId, forced: bool) -> Task<Message> {
        // A tmux pane reconnects its whole tmux connection.
        if let Some(task) = self.tmux_reconnect_pane(id) {
            return task;
        }
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        if pane.status.is_running() && !forced {
            return Task::none();
        }
        let Some(launch) = pane.launch.clone() else {
            return Task::none();
        };
        // Its shared connection may have died with the network: it is stopped first.
        if let Some(task) =
            self.stop_suspect_first(sshmux_app::Waiter::Pane { id, forced }, &launch)
        {
            return task;
        }
        let Some(pane) = self.pane_by_id(id) else {
            return Task::none();
        };
        let size = grid_size_of(&pane.session);
        let old_live = pane.session.has_process();
        // A process (a PTY) for an idle pane needs a free slot; an ended one gives its own.
        if self.connect_limit_reached(old_live) {
            return Task::none();
        }
        let mut shared = false;
        // A serial console opens its device (`serial_app.rs`); mosh and telnet need their program.
        let serial = self.serial_session(id, &launch, size);
        let command = || conntype::require(launch.connect).and_then(|()| launch.command());
        let started = serial.unwrap_or_else(|| {
            command().and_then(|(program, args)| {
                let (program, sharing) = self.host_shell(&launch, program, args);
                shared = sharing;
                // With persistent sessions the connection runs in the session service too.
                self.start_session(id, Some(program), None, size, &[], true)
                    .map_err(|err| hosts::printable(&err.to_string()))
            })
        });
        let session = match started {
            Ok(session) => session,
            Err(error) => {
                let target = hosts::printable(&launch.title());
                self.add_notice(i18n::fill(
                    tr("Could not connect to {host}: {error}"),
                    &[("host", &target), ("error", &error)],
                ));
                let group = self.locate(id).and_then(|(index, _)| {
                    let tag = self.w.tabs[index].group.as_ref()?;
                    Some((tag.id, tag.name.clone()))
                });
                self.failures.record(failures::Failure {
                    at: clock::now_secs(),
                    pane: id,
                    target,
                    end: failures::End::not_started(&error),
                    tail: Vec::new(),
                    group,
                });
                self.rules.queue(rules_app::Queued::Connection {
                    pane: id,
                    event: rules::ConnEvent::Failed,
                    facts: None,
                });
                return Task::none();
            }
        };
        self.record_host(&launch.host(), launch.user.as_deref());
        // A recording of the ended connection can still run (no `Exit` followed, e.g. a dead
        // event loop): it is finished and reported now, not dropped with the old session.
        let _ = self.stop_recording(id);
        // A Reconnect still waiting for `ssh -O stop` was for the session replaced now.
        self.mux.settled(id);
        let Some(pane) = self.pane_mut(id) else {
            return Task::none();
        };
        pane.session = session;
        pane.auto_record = modules::case::evidence_app::AutoRecord::Idle;
        pane.status = connection::Status::Running;
        pane.shared = shared;
        pane.net_warning = None;
        pane.line = guard::LineBuffer::new();
        pane.search = None;
        // The old session's prompts say nothing about the new one; the header row stays.
        pane.prompt.forget_session();
        pane.prompt_due = false;
        pane.done_watch = None;
        pane.clear_block_selection();
        pane.blocks = modules::blocks::app::PaneBlocks::default();
        pane.bookmarks.get_mut().clear();
        pane.title.clear();
        pane.connection = None;
        pane.cache.clear();
        self.rules.queue(rules_app::Queued::Connection {
            pane: id,
            event: rules::ConnEvent::Opened,
            facts: None,
        });
        self.auto_record_if_due(id)
    }

    /// A pane for `launch` that is not connected yet: an idle terminal (no
    /// process) showing the "Disconnected" bar. `name` defaults to the launch's
    /// title; the live flag follows the live pattern as for opened hosts.
    fn spawn_disconnected(
        &mut self,
        size: GridSize,
        launch: connection::Launch,
        name: Option<String>,
    ) -> Option<Pane> {
        // No process, no PTY: only the most panes in all count (see `recovery_app.rs`).
        if self.idle_pane_limit_reached() {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        let session = Session::idle(
            id,
            size,
            cell_pixels(self.metrics),
            self.tx.clone(),
            self.fx.options.clone(),
        );
        let mut pane = Pane::new(id, session);
        pane.name = name
            .as_deref()
            .and_then(panename::sanitize_name)
            .or_else(|| panename::sanitize_name(&launch.title()));
        pane.launched = true;
        pane.live = self.is_live_host(&launch.host);
        pane.note = self.note_for(Some(launch.host.as_str()));
        pane.info = self.host_info_card(Some(launch.host.as_str()));
        pane.host = Some(launch.host.clone());
        pane.status = connection::Status::Disconnected;
        pane.launch = Some(launch);
        pane.editor = editor_app::PaneEditor::for_new_pane(self.settings.editor.enabled);
        Some(pane)
    }

    /// Connects every disconnected or ended host pane of tab `tab_index`, or of every tab of
    /// its group in every window ("Reconnect ended connections", see `group_app.rs`).
    fn connect_group(&mut self, tab_index: usize) -> Task<Message> {
        self.group_action(tab_index, group::GroupAction::ReconnectEnded)
    }
}

/// The host quick picker and the connection history.
impl App {
    /// Opens the host picker (or closes it, when it is open) and loads the hosts
    /// of the enabled sources on a background thread.
    fn toggle_picker(&mut self) -> Task<Message> {
        if self.w.picker.take().is_some() {
            return Task::none();
        }
        self.open_picker(None)
    }

    /// Opens the host picker (replacing one that is open), with `query` already typed.
    pub(crate) fn open_picker(&mut self, query: Option<String>) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        let mut picker = picker::Picker::new();
        if let Some(query) = query {
            picker.set_query(query);
        }
        picker.set_notes(Arc::clone(&self.host_notes));
        picker.set_docs(
            Arc::clone(&self.host_info),
            host_info_app::lists_for(&self.host_info, &self.inventory.host_lists()),
        );
        let (id, search) = (picker.load_id, picker.search_id.clone());
        self.w.picker = Some(picker);
        let config::Hosts {
            history, teleport, ..
        } = self.settings.hosts;
        let load = Task::perform(
            updater::blocking(move || picker::load(history, teleport)),
            move |result| Message::Picker(picker::Msg::Loaded(id, result)),
        );
        // A note edited by hand shows when the picker opens.
        Task::batch([
            iced::widget::operation::focus(search),
            load,
            notes_app::read_later(),
        ])
    }

    /// Keys while the picker is open; none of them reaches a shell. `captured`:
    /// one of its input fields has already handled the key (typed text, Escape).
    /// The picker shortcut closes it again; zoom keeps working.
    fn picker_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        captured: bool,
    ) -> Task<Message> {
        let action = self.key_action(key, modifiers, text);
        let Some(picker) = self.w.picker.as_mut() else {
            return Task::none();
        };
        if let Some(command) = picker::key_command(key, modifiers) {
            match command {
                picker::KeyCommand::Move(delta) => picker.move_highlight(delta),
                picker::KeyCommand::Toggle(delta) => {
                    let index = picker.highlight;
                    picker.toggle(index);
                    picker.move_highlight(delta);
                }
                picker::KeyCommand::Open => {
                    let request = picker.open_request();
                    return self.open_picked(request);
                }
                picker::KeyCommand::Close => {
                    self.w.picker = None;
                    return Task::none();
                }
            }
            return self.picker_scroll();
        }
        match action {
            Some(Action::ConnectToHost) => {
                self.w.picker = None;
                Task::none()
            }
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                self.run_action(action)
            }
            // Typing while neither field has the focus (after a click elsewhere):
            // back into the search field.
            _ if !captured && !matches!(key, Key::Named(_)) => {
                iced::widget::operation::focus(picker.search_id.clone())
            }
            _ => Task::none(),
        }
    }

    /// Scrolls the picker's list so that the highlighted row is visible.
    fn picker_scroll(&mut self) -> Task<Message> {
        let Some(picker) = self.w.picker.as_mut() else {
            return Task::none();
        };
        let Some(offset) = picker.scroll_target() else {
            return Task::none();
        };
        let (_, height) = picker.viewport();
        picker.scrolled(offset, height);
        iced::widget::operation::scroll_to(
            picker.list_id.clone(),
            iced::widget::operation::AbsoluteOffset { x: 0.0, y: offset },
        )
    }

    fn picker_message(&mut self, message: picker::Msg) -> Task<Message> {
        // The paired devices join the loaded hosts (their rows open their kept shells).
        let devices = if matches!(message, picker::Msg::Loaded(..)) {
            self.remote_shells_picker_rows()
        } else {
            Vec::new()
        };
        let Some(picker) = self.w.picker.as_mut() else {
            return Task::none();
        };
        match message {
            picker::Msg::Query(query) => {
                picker.set_query(query);
                let (_, height) = picker.viewport();
                picker.scrolled(0.0, height);
                return iced::widget::operation::scroll_to(
                    picker.list_id.clone(),
                    iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                );
            }
            picker::Msg::User(user) => picker.user = user,
            picker::Msg::Loaded(id, result) => {
                let result = result.map(|(mut hosts, errors)| {
                    hosts.extend(devices);
                    let (hosts, keys) = self.inventory.compose(
                        hosts,
                        self.settings.hosts.ssh_config,
                        self.settings.hosts.lists,
                    );
                    picker.set_inventory(Arc::clone(self.inventory.inventory()), keys);
                    (hosts, errors)
                });
                picker.loaded(id, result);
                for notice in self.inventory.take_notices() {
                    self.add_notice(notice);
                }
            }
            picker::Msg::Click(index) => {
                if picker.click(index, Instant::now()) {
                    let request = picker.open_row(index);
                    return self.open_picked(request);
                }
                return iced::widget::operation::focus(picker.search_id.clone());
            }
            picker::Msg::Scrolled { offset, height } => picker.scrolled(offset, height),
            picker::Msg::Docs(index) => {
                if let Some(link) = picker.docs_click(index) {
                    return self.picker_open_doc(link.shown().to_owned(), link.url);
                }
            }
            picker::Msg::OpenDoc(label, url) => return self.picker_open_doc(label, url),
            picker::Msg::Connect => {
                let request = picker.open_request();
                return self.open_picked(request);
            }
            picker::Msg::Close => self.w.picker = None,
        }
        Task::none()
    }

    /// Opens a documentation link of the picker like a link of the host info card (checked
    /// again; a link that asks first closes the picker, so the question is seen).
    fn picker_open_doc(&mut self, label: String, url: String) -> Task<Message> {
        let task = self.host_info_message(host_info_app::Msg::Open(label, url));
        if self.w.link_confirm.is_some() {
            self.w.picker = None;
        }
        task
    }

    /// Closes the picker and opens what was chosen (nothing: the picker stays).
    fn open_picked(&mut self, request: Option<picker::Open>) -> Task<Message> {
        let Some(open) = request else {
            return Task::none();
        };
        self.w.picker = None;
        // A paired device's row opens its kept shells, never a connection to its name.
        let (devices, hosts): (Vec<_>, Vec<_>) =
            open.hosts.into_iter().partition(picker::is_device_row);
        let shells = match devices
            .first()
            .and_then(|row| self.remote_shells_picked(row))
        {
            Some(device) => {
                self.run_palette_command(palette_entries::Command::RemoteShells(device))
            }
            None => Task::none(),
        };
        if hosts.is_empty() {
            return shells;
        }
        Task::batch([shells, self.open_hosts(open.name, hosts, open.user)])
    }

    /// Looks for ssh/tsh connections started in a pane (the pane's foreground
    /// process, two small reads in /proc per pane) and adds new ones to the host
    /// history on a background thread. Panes started with their own program by
    /// Patina are skipped: `open_hosts` has recorded them already.
    fn watch_connections(&mut self) -> Task<Message> {
        // Followed for the history and for tabs named after their ssh host.
        let history = self.settings.hosts.history;
        if !history && !self.settings.extras.tab_name_from_host {
            return Task::none();
        }
        let mut found = Vec::new();
        for tab in all_tabs_mut(&mut self.w, &mut self.parked) {
            for (_, pane) in tab.panes.iter_mut().filter(|(_, pane)| !pane.launched) {
                let current = pane.foreground_connection();
                found.extend(picker::connection_to_record(&mut pane.connection, current));
            }
        }
        let Some(path) = hosts::history::default_path().filter(|_| history && !found.is_empty())
        else {
            return Task::none();
        };
        Task::future(updater::blocking(move || {
            for seen in found {
                if let Err(err) =
                    hosts::history::record(&path, &seen.host, seen.user.as_deref(), seen.connect)
                {
                    eprintln!("Could not update the host history: {err}");
                }
            }
        }))
        .discard()
    }
}

/// The command palette.
impl App {
    /// What the palette's entries are built from.
    fn palette_snapshot(&self) -> palette_entries::Snapshot<'_> {
        let tabs = self
            .w
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| palette_entries::TabInfo {
                id: tab.id,
                title: self.present_text(Self::tab_label(
                    tab,
                    self.settings.extras.tab_name_from_host,
                )),
                detail: tab
                    .group
                    .as_ref()
                    .map(|group| group.name.clone())
                    .or_else(|| {
                        tab.panes
                            .get(tab.focus())
                            .and_then(|pane| pane.host.clone())
                    }),
                active: index == self.w.active,
            })
            .collect();
        let host_lists = crate::inventory_lists::saved();
        // The panes a snippet would reach, looked at once (not once per snippet), and only if
        // a snippet has a scope.
        let reached = if self
            .settings
            .snippets
            .list
            .iter()
            .any(|snippet| !snippet.scope.is_everywhere())
        {
            self.snippet_targets()
        } else {
            Vec::new()
        };
        let info = |snippet: &snippets::Snippet| {
            let everywhere = snippet.scope.is_everywhere();
            palette_entries::SnippetInfo {
                name: snippet.name.clone(),
                hint: snippets::hint_of(snippet),
                scope: (!everywhere).then(|| snippet.scope.describe()),
                misses: if everywhere {
                    Vec::new()
                } else {
                    Self::scope_misses(&snippet.scope, &reached, &host_lists)
                },
                panes: reached.len(),
            }
        };
        // The active workspace offers only its own snippets.
        let workspace = self.active_workspace();
        let snippets = self
            .settings
            .snippets
            .list
            .iter()
            .filter(|snippet| workspace.is_none_or(|space| space.offers_snippet(&snippet.name)))
            .map(info)
            .collect();
        let lists = host_lists
            .into_iter()
            .map(|list| palette_entries::ListInfo {
                hosts: list.hosts.len(),
                name: list.name,
            })
            .collect();
        let ring = self.tab().ring();
        let (vpn_profiles, vpn_off) = self.palette_vpn();
        palette_entries::Snapshot {
            keymap: &self.keymap,
            comfort: self.comfort_info(),
            tabs,
            agents: self.agent_infos(),
            lists,
            can_jump_prompts: self.focused().session.can_jump_prompts(),
            has_selection: self.focused().session.has_copyable_selection(),
            several_panes: self.tab().panes.len() > 1,
            maximised: self.tab().panes.maximized().is_some(),
            bars: self.bars_present(),
            recording: Self::can_record(self.focused())
                .then(|| self.focused().session.is_recording()),
            profiles: self.profile_choices(),
            snippets,
            plugin_commands: self.plugin_palette_commands(),
            show_hidden_snippets: self.w.snippets_show_hidden,
            copy_markdown: self.settings.extras.copy_markdown,
            copy_whole_block: self.settings.extras.copy_without_prompt,
            can_jump_failed: self.focused().session.has_failed_blocks(),
            block_table: self.focused().palette_block().is_some_and(|block| {
                let pane = self.focused().id;
                self.block_table(menu::BlockRef { pane, block }).is_some()
            }),
            automatic: self.automatic_active(),
            block: self
                .focused()
                .palette_block()
                .map(|block| self.focused().rerun_command(block).is_ok()),
            pane_zoomed: self.focused().zoom != 0,
            several_windows: self.windows().filter(|win| !win.dropdown).count() > 1,
            layouts: self
                .settings
                .layouts
                .list
                .iter()
                .map(|layout| palette_entries::LayoutInfo {
                    name: layout.name.clone(),
                    hint: layout.summary(),
                })
                .collect(),
            workspaces: palette_entries::WorkspacesInfo {
                list: self
                    .settings
                    .workspaces
                    .list
                    .iter()
                    .map(|space| (space.name.clone(), space.summary()))
                    .collect(),
                active: workspace.map(|space| space.name.clone()),
            },
            scheme: self.settings.appearance.scheme,
            broadcast: palette_entries::BroadcastState {
                on: ring.is_some(),
                grouped: self.tab().group.is_some(),
                result: self.compare.has_result_for(ring),
                focused_excluded: self
                    .focused()
                    .ring
                    .is_some()
                    .then_some(self.focused().broadcast_excluded),
            },
            // Switched off, the broadcast module offers neither its selections nor its history.
            saved_selections: if self.modules.is_enabled(crate::modules::broadcast::ID) {
                self.selections
                    .list
                    .iter()
                    .map(|selection| palette_entries::SelectionInfo {
                        name: selection.name.clone(),
                        summary: selection.summary(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            broadcast_history: if self.modules.is_enabled(crate::modules::broadcast::ID) {
                self.palette_history()
            } else {
                Vec::new()
            },
            tunnels: self.palette_tunnels(),
            vpn_profiles,
            vpn_off,
            tmux: self.tmux_palette(),
            editor_history: self.palette_editor_history(),
            shared_connection: self.palette_shared_connection(),
            host_docs: self.docs_menu_entry(self.focused().id).is_some(),
            ssh_host: self.command_ssh_host(),
            modules: self.modules.set(),
            watch: self.palette_watch(),
            remote_devices: self.remote_shells_devices(),
            tab: palette_entries::TabState {
                pinned: self.tab().pinned,
                protected: self.tab().protected,
                color: self.tab().color,
                right: self.w.active + 1 < self.w.tabs.len(),
                hosts: self.host_actions(self.w.active),
            },
        }
    }

    /// The profiles as the palette and the menu at "+" list them: the built-in one, then the stored ones.
    fn profile_choices(&self) -> Vec<palette_entries::ProfileInfo> {
        profile_menu::items(&self.settings.profiles)
            .into_iter()
            .map(|item| palette_entries::ProfileInfo {
                name: item.name,
                label: item.label,
                is_default: item.is_default,
            })
            .collect()
    }

    /// Opens the palette (or closes it, when it is open).
    fn toggle_palette(&mut self) -> Task<Message> {
        if self.w.palette.take().is_some() {
            return Task::none();
        }
        self.open_palette(None)
    }

    /// Opens the palette; `only`: with the entries of this kind alone (see `palette::State::open_with_kind`).
    fn open_palette(&mut self, only: Option<palette_entries::Kind>) -> Task<Message> {
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.all_search = None;
        self.w.input_line_focused = false;
        // The snippets for other panes stay hidden until asked for, at every opening.
        self.w.snippets_show_hidden = false;
        let entries = palette_entries::build(&self.palette_snapshot());
        let visible = palette::visible_rows(Size::new(self.w.window_width, self.w.window_height));
        let state = match only {
            Some(kind) => palette::State::open_with_kind(entries, &self.palette_mru, visible, kind),
            None => palette::State::new(entries, &self.palette_mru, visible),
        };
        let focus = iced::widget::operation::focus(state.input_id.clone());
        self.w.palette = Some(state);
        focus
    }

    /// Keys while the palette is open; none of them reaches a shell. `captured`: its
    /// search field has already handled the key (typed text, Escape). The palette
    /// shortcut closes it again; zoom keeps working.
    fn palette_key(
        &mut self,
        key: &Key,
        modifiers: Modifiers,
        text: Option<&str>,
        captured: bool,
    ) -> Task<Message> {
        let action = if matches!(key, Key::Named(Named::Help)) {
            Some(Action::ShowShortcuts)
        } else {
            self.key_action(key, modifiers, text)
        };
        let Some(state) = self.w.palette.as_mut() else {
            return Task::none();
        };
        if let Some(command) = palette::key_command(key, modifiers) {
            match command {
                palette::KeyCommand::Run => {
                    let selected = state.selected;
                    return self.palette_run(selected);
                }
                palette::KeyCommand::Close => {
                    self.w.palette = None;
                    return Task::none();
                }
                navigation => state.navigate(navigation),
            }
            return self.palette_scroll();
        }
        match action {
            Some(Action::CommandPalette) => {
                self.w.palette = None;
                Task::none()
            }
            Some(Action::ShowShortcuts) => self.run_comfort_action(Action::ShowShortcuts),
            Some(action @ (Action::ZoomIn | Action::ZoomOut | Action::ZoomReset)) => {
                self.run_action(action)
            }
            // Typing while the field has lost the focus (after a click elsewhere): back into it.
            _ if !captured && !matches!(key, Key::Named(_)) => {
                iced::widget::operation::focus(state.input_id.clone())
            }
            _ => Task::none(),
        }
    }

    /// Scrolls the palette's list so that the selected row is visible.
    fn palette_scroll(&mut self) -> Task<Message> {
        let Some(state) = self.w.palette.as_mut() else {
            return Task::none();
        };
        let Some(offset) = state.scroll_target() else {
            return Task::none();
        };
        state.scrolled(offset);
        iced::widget::operation::scroll_to(
            state.list_id.clone(),
            iced::widget::operation::AbsoluteOffset { x: 0.0, y: offset },
        )
    }

    fn palette_message(&mut self, message: palette::Msg) -> Task<Message> {
        let Some(state) = self.w.palette.as_mut() else {
            return Task::none();
        };
        match message {
            palette::Msg::Query(query) => {
                state.set_query(query);
                state.scrolled(0.0);
                return iced::widget::operation::scroll_to(
                    state.list_id.clone(),
                    iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
                );
            }
            palette::Msg::Click(index) => return self.palette_run(index),
            palette::Msg::Scrolled(offset) => state.scrolled(offset),
            palette::Msg::Close => self.w.palette = None,
        }
        Task::none()
    }

    /// Closes the palette, remembers the entry in the recent list and carries it out.
    fn palette_run(&mut self, index: usize) -> Task<Message> {
        let Some(state) = self.w.palette.take() else {
            return Task::none();
        };
        let Some(entry) = state.entry_at(index) else {
            // Nothing there (no matches): the palette stays open.
            self.w.palette = Some(state);
            return Task::none();
        };
        let (id, command) = (entry.id.clone(), entry.command.clone());
        // A row that does nothing (a fixed key in the shortcut overview): the palette stays open.
        if command == palette_entries::Command::Noop {
            self.w.palette = Some(state);
            return Task::none();
        }
        // "Show hidden snippets" changes the list in place: the palette stays open.
        if let palette_entries::Command::ShowHiddenSnippets(on) = command {
            let mut state = state;
            self.w.snippets_show_hidden = on;
            state.replace_entries(palette_entries::build(&self.palette_snapshot()));
            let focus = iced::widget::operation::focus(state.input_id.clone());
            let top = iced::widget::operation::scroll_to(
                state.list_id.clone(),
                iced::widget::operation::AbsoluteOffset { x: 0.0, y: 0.0 },
            );
            self.w.palette = Some(state);
            return Task::batch([focus, top]);
        }
        // The broadcast history has its own order (newest first); closed tabs, bookmarks and the
        // shortcut overview's rows are no commands to repeat.
        if !palette_entries::skips_recent(&id) {
            self.palette_mru.touch(&id);
        }
        self.run_palette_command(command)
    }

    /// Carries out a palette command through the code of the feature it stands for,
    /// so confirmations, the live warning and the host checks apply as always.
    fn run_palette_command(&mut self, command: palette_entries::Command) -> Task<Message> {
        use palette_entries::Command;
        match command {
            Command::Action(action) => self.run_action(action),
            Command::Run(id) => self.run_user_command(&id),
            command @ (Command::Noop
            | Command::Reopen(_)
            | Command::SaveScrollback
            | Command::ViewScrollback
            | Command::ResetTerminal
            | Command::JumpBookmark(_)
            | Command::ClearBookmarks
            | Command::ShowBookmarks) => self.run_comfort_command(command),
            Command::SettingsPage(category) => {
                self.open_settings();
                self.settings_message(settings_ui::Message::Select(category))
            }
            Command::RemoteShells(device) => {
                self.open_settings();
                let task = self
                    .settings_message(settings_ui::Message::Select(settings_ui::Category::Remote));
                self.remote_shells_list(Some(device));
                task
            }
            Command::OpenHostList(name) => self.open_host_dialog_with_list(&name),
            Command::WhatsNew => self.open_whats_new(),
            Command::Customize => self.customize_open(),
            command @ (Command::PickClip(_) | Command::ClearClips) => {
                self.run_clip_command(command)
            }
            Command::Secrets(command) => self.secrets_command(command),
            Command::Search(cmd) => self.search_command(cmd),
            Command::Failures => self.open_failures(None),
            Command::TunnelStart(name) => self.tunnel_message(tunnel_list::Msg::Start(name)),
            Command::TunnelStop(name) => self.tunnel_message(tunnel_list::Msg::Stop(name)),
            Command::VpnStart(name) => self.vpn_message(vpn_app::Msg::Start(name)),
            Command::VpnOff(pane) => self.vpn_message(vpn_app::Msg::Off(pane)),
            Command::TmuxConnect => self.tmux_connect(),
            Command::TmuxReconnect => self.tmux_reconnect_focused(),
            Command::TmuxNewWindow => {
                self.tmux_new_window();
                Task::none()
            }
            Command::TmuxDetach => {
                self.tmux_detach_focused();
                Task::none()
            }
            Command::InsertSnippet(name) => self.insert_snippet(&name),
            Command::ClearEditorHistory => self.clear_editor_history(),
            Command::DisconnectShared => {
                self.sharing_message(sshmux_app::Msg::Disconnect(self.focused().id))
            }
            Command::HostDocs => self.host_docs(self.focused().id),
            Command::Watch => self.watch_message(watch_app::Msg::Open(self.focused().id)),
            Command::StopWatch => {
                self.stop_watch(self.focused().id, watch::Stop::User);
                Task::none()
            }
            Command::Plugin { plugin, command } => self.run_plugin_command(&plugin, &command),
            Command::PluginPanel { plugin, panel } => self.toggle_plugin_panel(&plugin, &panel),
            Command::PluginView { plugin, panel, tab } => {
                self.open_plugin_pane(&plugin, &panel, tab)
            }
            // Only meaningful in the open palette (`palette_run` handles it there).
            Command::ShowHiddenSnippets(on) => {
                self.w.snippets_show_hidden = on;
                Task::none()
            }
            Command::OpenLayout(name) => self.open_layout(&name),
            Command::SaveTabAsLayout => self.save_as_layout(LayoutScope::Tab),
            Command::SaveWindowAsLayout => self.save_as_layout(LayoutScope::Window),
            Command::SaveAllWindowsAsLayout => self.save_as_layout(LayoutScope::AllWindows),
            Command::SwitchWorkspace(name) => self.switch_workspace(&name),
            Command::SaveAsWorkspace => self.save_as_workspace(),
            Command::LeaveWorkspace => self.leave_workspace(),
            Command::NewTabWithProfile(name) => {
                self.new_tab_with(Some(&name));
                Task::none()
            }
            Command::SetScheme(id) => match config::SchemeSetting::from_id(&id) {
                // The same change as choosing the card in the settings (saved after a short while).
                Some(setting) => {
                    let settings = settings_ui::Change::Scheme(setting).applied_to(&self.settings);
                    self.update_message(Message::settings_changed(settings))
                }
                None => Task::none(),
            },
            Command::Broadcast(choice) => self.broadcast_choice(choice),
            Command::BroadcastSelection(name) => {
                self.apply_selection(&name);
                Task::none()
            }
            Command::CopyAsMarkdown => self.copy_markdown(self.focused().id),
            Command::SelectionCompare(mark) => self.selection_compare(mark),
            Command::ResetPaneZoom => {
                let id = self.focused().id;
                self.reset_pane_zoom(id);
                Task::none()
            }
            Command::SwitchTab(id) => {
                if let Some(index) = self.tab_index(id) {
                    self.select_tab(index);
                }
                Task::none()
            }
            Command::ShowPane(id) => self.show_agent_pane(id),
            Command::TabChoice(choice) => {
                let id = self.tab().id;
                self.tab_choice(id, choice)
            }
        }
    }
}

/// What "Save … as layout" saves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LayoutScope {
    Tab,
    Window,
    AllWindows,
}

/// Saved layouts (see `layouts.rs`): opening one, saving the tab, the window or all windows as one.
impl App {
    /// Opens the tabs of the layout `name` after the ones there are and shows its active tab;
    /// the tabs of its other windows (a layout of several windows) open in new windows. They are
    /// restored like the session: host panes come back disconnected.
    fn open_layout(&mut self, name: &str) -> Task<Message> {
        let Some(layout) = self.settings.layouts.get(name) else {
            self.add_notice(i18n::fill(
                tr("The layout “{name}” no longer exists."),
                &[("name", &palette_entries::plain(name))],
            ));
            return Task::none();
        };
        let id = layout.id;
        let snapshot = layout.to_snapshot();
        let Some((first, restored)) = self.append_snapshot(&snapshot) else {
            self.add_notice(i18n::fill(
                tr("The layout “{name}” could not be opened: none of its panes started."),
                &[("name", &palette_entries::plain(name))],
            ));
            return Task::none();
        };
        // Opened by hand, the start layout's tabs are its tabs too ("Both" leaves them out
        // of the session, else they would come back twice).
        self.mark_layout_tabs(first, id);
        let windows = self.restore_windows(first, &restored, &snapshot);
        // Its pinned tabs join the pinned ones at the left.
        self.pinned_first();
        self.select_tab(self.w.active);
        windows
    }

    /// Marks the tabs from `first` on as tabs of the layout `id`.
    fn mark_layout_tabs(&mut self, first: usize, id: layouts::LayoutId) {
        for tab in self.w.tabs.iter_mut().skip(first) {
            if !tab.layouts.contains(&id) {
                tab.layouts.push(id);
            }
        }
    }

    /// Puts the pinned tabs first, each group in its order (tabs added after others, by a
    /// layout or by the start layout and the session, may be pinned). The shown tab stays.
    fn pinned_first(&mut self) {
        if self
            .w
            .tabs
            .windows(2)
            .all(|pair| pair[0].pinned || !pair[1].pinned)
        {
            return;
        }
        let shown = self.w.tabs.get(self.w.active).map(|tab| tab.id);
        let (mut tabs, rest): (Vec<Tab>, Vec<Tab>) = std::mem::take(&mut self.w.tabs)
            .into_iter()
            .partition(|tab| tab.pinned);
        tabs.extend(rest);
        self.w.tabs = tabs;
        self.w.active = shown.and_then(|id| self.tab_index(id)).unwrap_or(0);
    }

    /// "Save tab as layout…", "Save window as layout…" and "Save all windows as layout…": adds a
    /// layout of the visible tab, of all tabs of the window or of all windows under a free name
    /// and shows it in the settings, with the cursor in its name.
    fn save_as_layout(&mut self, scope: LayoutScope) -> Task<Message> {
        // A tmux tab is tmux's to keep.
        if matches!(scope, LayoutScope::Tab) && self.tmux_guard() {
            return Task::none();
        }
        let snapshot = self.window_snapshot();
        let layout = match scope {
            LayoutScope::Tab => {
                let tab = snapshot.tabs.into_iter().nth(snapshot.active);
                let tabs: Vec<_> = tab.into_iter().collect();
                layouts::SavedLayout::from_tabs(
                    Self::tab_label(self.tab(), self.settings.extras.tab_name_from_host),
                    0,
                    &tabs,
                )
            }
            LayoutScope::Window => layouts::SavedLayout::from_tabs(
                tr("Window").to_owned(),
                snapshot.active,
                &snapshot.tabs,
            ),
            // The dropdown window is never part of a layout.
            LayoutScope::AllWindows => layouts::SavedLayout::from_snapshot(
                tr("Windows").to_owned(),
                &self.snapshot_of(|win| !win.dropdown),
            ),
        };
        let mut settings = self.settings.clone();
        let added = layout.and_then(|layout| settings.layouts.add(layout));
        let index = match added {
            Ok(index) => index,
            Err(problem) => {
                self.add_notice(problem.message());
                return Task::none();
            }
        };
        // The saved tabs are the layout's tabs now: made the start layout under "Both", they
        // come from it at the next start (and not from the session as well).
        let id = settings.layouts.list[index].id;
        match scope {
            LayoutScope::Tab => {
                if let Some(tab) = self.w.tabs.get_mut(self.w.active) {
                    tab.layouts.push(id);
                }
            }
            LayoutScope::Window => self.mark_layout_tabs(0, id),
            LayoutScope::AllWindows => self.for_each_window(|app| {
                if !app.w.dropdown {
                    app.mark_layout_tabs(0, id);
                }
            }),
        }
        let saved = self.update_message(Message::settings_changed(settings));
        self.open_settings();
        let page =
            self.settings_message(settings_ui::Message::Select(settings_ui::Category::Layouts));
        if let Some(dialog) = &mut self.settings_dialog {
            dialog.layouts.select(index, &self.settings);
        }
        let field = iced::widget::Id::from(settings_layouts::NAME_FIELD);
        let focus = iced::widget::operation::focus(field.clone()).chain(Task::done(
            Message::Settings(settings_ui::Message::FieldFocused(field)),
        ));
        Task::batch([saved, page, focus])
    }
}

/// Snippets (see `snippets.rs`): opening the list, asking for placeholder values, inserting.
impl App {
    /// "Snippets…": the palette with the snippets alone. Without any snippet there is nothing to
    /// choose, so the settings page where the first one is made opens instead.
    fn open_snippets(&mut self) -> Task<Message> {
        if self.settings.snippets.list.is_empty() {
            self.w.menu = None;
            self.open_settings();
            return self.settings_message(settings_ui::Message::Select(
                settings_ui::Category::Snippets,
            ));
        }
        self.open_palette(Some(palette_entries::Kind::Snippet))
    }

    /// Inserts the snippet `name` into the focused pane. With placeholders the card asks for their
    /// values first; the text then goes the way a paste goes (`snippet_send`).
    fn insert_snippet(&mut self, name: &str) -> Task<Message> {
        let snippet = self.settings.snippets.get(name).cloned();
        self.insert_snippet_checked(snippet)
    }

    /// Inserts `snippet` (the user's own, or one of the plugin `plugin`) after the checks of
    /// `insert_snippet`: one question at a time, not into a search bar, scope asked first.
    pub(crate) fn insert_snippet_checked(
        &mut self,
        snippet: Option<snippets::Snippet>,
    ) -> Task<Message> {
        // Another question is open: one at a time.
        if [Modal::RunConfirm, Modal::PasteConfirm, Modal::SnippetScope]
            .into_iter()
            .any(|modal| self.is_open(modal))
        {
            return Task::none();
        }
        // Like a paste, a snippet never reaches the shell while the search bar or the name
        // field has the keyboard.
        if self.focused().search.is_some() || self.focused().rename.is_some() {
            self.add_notice(tr("Close the search bar or the name field first.").to_owned());
            return Task::none();
        }
        let Some(snippet) = snippet else {
            return Task::none();
        };
        // Meant for other panes: asked first (the panes are looked at again, they may have changed).
        if !snippet.scope.is_everywhere() {
            let reached = self.snippet_targets();
            let host_lists = crate::inventory_lists::saved();
            let misses = Self::scope_misses(&snippet.scope, &reached, &host_lists);
            if !misses.is_empty() {
                self.w.menu = None;
                self.w.profile_menu = None;
                self.w.input_line_focused = false;
                self.w.snippet_scope_confirm = Some(snippet_scope::Pending {
                    name: snippet.name.clone(),
                    scope: snippet.scope.describe(),
                    misses,
                    total: reached.len(),
                    enter: snippet.enter,
                });
                // Cancel (the first button) has the focus; Enter keeps cancelling.
                self.w.confirm_focus = focus::Ring::starting_at(0);
                focus::clear(focus::Scope::SnippetScopeConfirm);
                return Task::none();
            }
        }
        self.insert_snippet_now(snippet)
    }

    /// Inserts a snippet whose scope was checked (or that the user wants anyway): the card asks
    /// for the placeholder values first, if it has any.
    fn insert_snippet_now(&mut self, snippet: snippets::Snippet) -> Task<Message> {
        if snippets::placeholders(&snippet.text).is_empty() {
            return self.snippet_send(snippet.text, snippet.enter);
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::SnippetCard);
        let values = self.snippet_values.get(&snippet.name);
        let mut card = snippet_card::State::new(snippet, values);
        card.pane = Some(self.focused().id);
        let focus = card.focus_first().map(Message::SnippetCard);
        self.w.snippet_card = Some(card);
        focus
    }

    /// Sends the final text of a snippet, with Enter after it if `enter`. This is the path of a
    /// paste into the focused pane, and nothing shorter: with broadcast on it reaches every
    /// participating pane, a multi-line text into several panes asks first, and a dangerous
    /// command that a live pane would run asks too (see `paste_with`, `live_warning`). A
    /// plugin's snippet (`plugin`) with a line break always asks first, showing all of it
    /// (`hold_plugin_snippet`), also with the input editor on: once confirmed it goes to the
    /// shell directly, as other plugin text does. Everything else goes into an input editor
    /// that takes the keys.
    fn snippet_send(&mut self, text: String, enter: bool) -> Task<Message> {
        // Whatever the text is made of, control characters other than line breaks and tabs never get through.
        let text = snippets::clean_text(&text);
        if text.is_empty() && !enter {
            return Task::none();
        }
        let source = self.focused().id;
        // Into the input editor that takes the keys; with Enter it is sent from there.
        let text = match self.editor_takes_snippet(text, enter) {
            Ok(task) => return task,
            Err(text) => text,
        };
        self.paste_with(source, text, Some(enter))
    }

    /// The panes a snippet from the focused pane would reach (with broadcast: all the
    /// participating ones, else the focused one), with their labels and what they are.
    fn snippet_targets(&self) -> Vec<(String, snippet_scope::Target)> {
        let focused = self.focused().id;
        let mut ids = self.input_targets(Origin::Snippet(focused, false));
        if ids.is_empty() {
            ids.push(focused);
        }
        ids.into_iter()
            .filter_map(|id| {
                let (tab, pane) = self.tab_and_pane(id)?;
                Some((Self::pane_label(pane), self.scope_target(tab, pane)))
            })
            .collect()
    }

    /// What a pane is for the scope of a snippet: its remote hosts (the one Patina connected
    /// it to or the ssh/tsh running in it, then the host its prompt shows unless that is this
    /// computer), its profile and its tab's group. A best guess, not a safety check.
    fn scope_target(&self, tab: &Tab, pane: &Pane) -> snippet_scope::Target {
        let mut target = snippet_scope::Target {
            hosts: Vec::new(),
            profile: pane.profile.clone(),
            group: tab.group.as_ref().map(|group| group.name.clone()),
        };
        if let Some(host) = &pane.host {
            target.add_host(host);
        } else if let Some(seen) = pane.foreground_connection() {
            target.add_host(&seen.host);
        }
        if let Some(host) = pane.prompt_remote_host() {
            target.add_host(host);
        }
        target
    }

    /// The labels of the panes in `reached` that `scope` does not fit.
    fn scope_misses(
        scope: &snippet_scope::Scope,
        reached: &[(String, snippet_scope::Target)],
        lists: &[hosts::lists::HostList],
    ) -> Vec<String> {
        reached
            .iter()
            .filter(|(_, target)| !snippet_scope::matches(scope, target, lists))
            .map(|(label, _)| label.clone())
            .collect()
    }

    /// The answer to "insert anyway?".
    fn snippet_scope_message(&mut self, message: snippet_scope::Msg) -> Task<Message> {
        let Some(pending) = self.w.snippet_scope_confirm.take() else {
            return Task::none();
        };
        focus::clear(focus::Scope::SnippetScopeConfirm);
        if message != snippet_scope::Msg::Insert {
            return Task::none();
        }
        // The snippet may have changed or gone meanwhile; the checks of a paste still follow.
        let snippet = self.settings.snippets.get(&pending.name).cloned();
        match snippet {
            Some(mut snippet) => {
                // Picked from the input editor's list: still only into the field.
                snippet.enter &= pending.enter;
                self.insert_snippet_now(snippet)
            }
            None => Task::none(),
        }
    }

    /// Keys while "insert anyway?" is open: Enter and Escape cancel; Tab moves between the
    /// buttons, Enter and Space press the one with the focus.
    fn snippet_scope_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.snippet_scope_message(snippet_scope::Msg::Cancel);
        }
        match focus::card_key(
            &mut self.w.confirm_focus,
            focus::Scope::SnippetScopeConfirm,
            key,
            modifiers,
            (Named::Enter, snippet_scope::Msg::Cancel),
        ) {
            Some(message) => self.snippet_scope_message(message),
            None => Task::none(),
        }
    }

    fn snippet_card_message(&mut self, message: snippet_card::Msg) -> Task<Message> {
        // Covered by the close question: the card takes nothing until it is answered.
        if self.w.pending_close.is_some() || self.w.pending_group.is_some() {
            return Task::none();
        }
        let Some(card) = &mut self.w.snippet_card else {
            return Task::none();
        };
        match card.update(message) {
            snippet_card::Outcome::Nothing => Task::none(),
            snippet_card::Outcome::Cancel => {
                self.w.snippet_card = None;
                Task::none()
            }
            snippet_card::Outcome::Insert { insertion, values } => {
                let name = card.snippet.name.clone();
                let pane = card.pane;
                self.w.snippet_card = None;
                self.snippet_values.insert(name, values);
                // The pane the snippet was checked for closed meanwhile (its shell ended, a
                // question closed it): the text never goes to whatever has the focus now.
                if pane.is_some_and(|pane| pane != self.focused().id) {
                    self.show_toast(
                        tr("The snippet was not inserted: its pane no longer has the focus.")
                            .to_owned(),
                    );
                    return Task::none();
                }
                self.snippet_send(insertion.text, insertion.enter)
            }
        }
    }

    /// Keys the card's fields left unhandled: nothing reaches the shell. Escape cancels,
    /// Ctrl+Enter inserts; Tab, Enter and Space operate the buttons.
    fn snippet_card_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        if matches!(key, Key::Named(Named::Escape)) {
            return self.snippet_card_message(snippet_card::Msg::Cancel);
        }
        if snippet_card::is_insert_chord(key, modifiers) {
            return self.snippet_card_message(snippet_card::Msg::Insert);
        }
        let Some(card) = self.w.snippet_card.as_mut() else {
            return Task::none();
        };
        let (message, task) = card.key(key, modifiers);
        let task = task.map(Message::SnippetCard);
        match message {
            Some(message) => Task::batch([task, self.snippet_card_message(message)]),
            None => task,
        }
    }
}

/// Text for a notice: control characters and those that reorder or hide text removed.
fn printable(text: &str) -> String {
    crate::cleantext::strip_hidden(text).collect()
}

/// The reasons the recorder gives, in the current language (others as they are).
fn reason_text(reason: &str) -> String {
    match reason {
        "the disk is full" => tr("the disk is full"),
        "permission denied" => tr("permission denied"),
        "the quota is used up" => tr("the quota is used up"),
        "the output came faster than it could be written" => {
            tr("the output came faster than it could be written")
        }
        "the recording folder is a symbolic link" => tr("the recording folder is a symbolic link"),
        "the recording folder is not a folder" => tr("the recording folder is not a folder"),
        "the recording folder belongs to another user" => {
            tr("the recording folder belongs to another user")
        }
        "other users can write to the recording folder" => {
            tr("other users can write to the recording folder")
        }
        other => return other.to_owned(),
    }
    .to_owned()
}

/// The "What's new" window.
impl App {
    /// The start-up check (see `whatsnew::decide`): opens the window if the version changed and
    /// the setting allows it. `dir` is the state folder (`None`: nothing can be remembered,
    /// nothing is shown).
    fn check_whats_new(&mut self, dir: Option<&Path>, used_before: bool, current: &str) {
        let all = changelog::embedded();
        let wanted = self.settings.general.whats_new;
        let releases = whatsnew::on_start(dir, used_before, current, &all, wanted);
        if !releases.is_empty() {
            self.w.menu = None;
            self.w.profile_menu = None;
            self.w.whats_new = Some(whatsnew::State::open(&all, current, wanted));
        }
    }

    /// Opens the window by hand, on the running version.
    fn open_whats_new(&mut self) -> Task<Message> {
        let state = whatsnew::State::open(
            &changelog::embedded(),
            env!("CARGO_PKG_VERSION"),
            self.settings.general.whats_new,
        );
        if state.entries().is_empty() {
            return Task::none();
        }
        self.w.menu = None;
        self.w.profile_menu = None;
        self.w.input_line_focused = false;
        focus::clear(focus::Scope::WhatsNew);
        self.w.whats_new = Some(state);
        Task::none()
    }

    fn close_whats_new(&mut self) {
        self.w.whats_new = None;
        focus::clear(focus::Scope::WhatsNew);
    }

    fn whats_new_message(&mut self, message: whatsnew::Msg) -> Task<Message> {
        match message {
            whatsnew::Msg::Close => self.close_whats_new(),
            whatsnew::Msg::Scrolled(height) => {
                if let Some(card) = &mut self.w.whats_new {
                    card.set_viewport(height);
                }
            }
            whatsnew::Msg::Select(index) => {
                return self.whats_new_page(|card| card.select(index));
            }
            whatsnew::Msg::Step(delta) => {
                return self.whats_new_page(|card| card.step(delta));
            }
            whatsnew::Msg::Try(index) => {
                let Some(action) = self.w.whats_new.as_ref().and_then(|c| c.action(index)) else {
                    return Task::none();
                };
                self.close_whats_new();
                return match action {
                    whatsnew_data::Action::Settings(category) => {
                        self.open_settings();
                        self.settings_message(settings_ui::Message::Select(category))
                    }
                    whatsnew_data::Action::Command(id) => self.run_user_command(id),
                };
            }
            whatsnew::Msg::Auto(on) => {
                if let Some(card) = &mut self.w.whats_new {
                    card.set_auto(on);
                }
                self.settings.general.whats_new = on;
                self.save_settings();
                self.dialog_reload();
            }
            whatsnew::Msg::Releases => {
                let url = whatsnew::RELEASES_URL;
                self.open_hyperlink(url, url, url, false, true);
            }
        }
        Task::none()
    }

    /// Changes the shown version with `change` (true: it changed); the page starts at its top.
    fn whats_new_page(
        &mut self,
        change: impl FnOnce(&mut whatsnew::State) -> bool,
    ) -> Task<Message> {
        let Some(card) = self.w.whats_new.as_mut() else {
            return Task::none();
        };
        if !change(card) {
            return Task::none();
        }
        focus::clear(focus::Scope::WhatsNew);
        iced::widget::operation::snap_to(
            card.scroll_id.clone(),
            iced::widget::operation::RelativeOffset::START,
        )
    }

    /// Keys while the window is open; none of them reaches a shell.
    fn whats_new_key(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        let Some(card) = self.w.whats_new.as_mut() else {
            return Task::none();
        };
        // Enter and Space press the control that has the ring; without a shown ring they close
        // the window, as Esc does.
        let ring_on = card.focus.shown().is_some();
        let command = match key {
            Key::Named(Named::Space) if !ring_on => Some(whatsnew::KeyCommand::Close),
            Key::Named(Named::Enter) if ring_on => None,
            _ => whatsnew::key_command(key, modifiers),
        };
        match command {
            Some(whatsnew::KeyCommand::Close) => {
                self.close_whats_new();
                Task::none()
            }
            Some(whatsnew::KeyCommand::Version(delta)) => {
                self.whats_new_page(|card| card.step(delta))
            }
            Some(whatsnew::KeyCommand::Home) => iced::widget::operation::snap_to(
                card.scroll_id.clone(),
                iced::widget::operation::RelativeOffset::START,
            ),
            Some(whatsnew::KeyCommand::End) => {
                iced::widget::operation::snap_to_end(card.scroll_id.clone())
            }
            Some(command) => match card.scroll_amount(command) {
                Some(amount) => iced::widget::operation::scroll_by(
                    card.scroll_id.clone(),
                    iced::widget::operation::AbsoluteOffset { x: 0.0, y: amount },
                ),
                None => Task::none(),
            },
            // Tab, Space and Enter on a control: the focus ring.
            None => match focus::card_key(
                &mut card.focus,
                focus::Scope::WhatsNew,
                key,
                modifiers,
                (Named::Escape, whatsnew::Msg::Close),
            ) {
                Some(message) => self.whats_new_message(message),
                None => Task::none(),
            },
        }
    }
}

/// Follows the desktop's scheme: every change the desktop portal reports comes as
/// `Message::SchemeChanged`; without a portal, `Message::SchemeTick` every
/// `SYSTEM_RECHECK_INTERVAL` (the first after one interval: the scheme was detected when the
/// setting was applied). Dropping the subscription ends the `gdbus` monitor.
fn scheme_watch() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::StreamExt;
    portal::watch(colors::SYSTEM_RECHECK_INTERVAL).map(|event| match event {
        portal::Event::Scheme(scheme) => Message::SchemeChanged(scheme),
        portal::Event::Poll => Message::SchemeTick,
    })
}

/// Ticks for `Message::SearchTick`; the first one comes after one interval.
fn search_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(search::TICK, || Message::SearchTick)
}

/// Ticks for `Message::PreviewTick`; the first one comes after one interval.
fn preview_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(modules::preview::view::TICK, || Message::PreviewTick)
}

/// How soon a prompt the busy terminal kept from being read is looked at again.
const PROMPT_RETRY: Duration = Duration::from_millis(100);

/// Ticks for `Message::ToastTick` while a short hint is shown.
fn toast_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(toast::TICK, || Message::ToastTick)
}

/// Ticks for `Message::PromptTick`; the first one comes after one interval.
fn prompt_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(PROMPT_RETRY, || Message::PromptTick)
}

/// How long after a change of the window's focus or a pointer leaving the window a tab's
/// hover changes without a fade (the pointer's enter follows the focus a moment later).
const HOVER_SETTLE: Duration = Duration::from_millis(250);

/// Frame ticks for `Message::AnimTick`; the first one comes after one interval.
fn anim_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(anim::TICK_INTERVAL, || Message::AnimTick)
}

/// The animations: which transitions start when the app state changes.
impl App {
    /// The setting, the environment and the system together allow animations.
    fn animations_wanted(&self) -> bool {
        anim::effective(
            self.settings.general.animations,
            self.anim_env_off,
            self.system_animations,
        )
    }

    /// The overlays that are open now (each fades in when it appears).
    fn open_overlays(&self) -> Vec<anim::Key> {
        use anim::Key;
        let mut keys = Vec::new();
        if self.w.menu.is_some()
            || self.w.profile_menu.is_some()
            || self.w.broadcast_menu.is_some()
            || self.w.tab_menu.is_some()
        {
            keys.push(Key::Menu);
        }
        keys.extend(
            Modal::KEY_ORDER
                .into_iter()
                .filter(|modal| self.is_open(*modal))
                .filter_map(Modal::anim_key),
        );
        keys.extend(
            self.tab()
                .panes
                .iter()
                .filter(|(_, pane)| pane.search.is_some())
                .map(|(_, pane)| Key::Search(pane.id)),
        );
        keys
    }

    /// Starts the transitions for what changed since the last call: new overlays,
    /// the tab under the pointer and the active tab. Asks the system's setting
    /// (in the background, at most once a minute) when an animation would start.
    fn sync_animations(&mut self, animations_before: bool) -> Task<Message> {
        let now = Instant::now();
        self.w.anims.set_enabled(self.animations_wanted());
        ui::set_reduce_motion(!self.animations_wanted());
        let open = self.open_overlays();
        let started = anim::newly_opened(&self.w.anim_seen.overlays, &open);
        let mut begins = !started.is_empty();
        for key in started {
            self.w
                .anims
                .animate_to(key, now, anim::OVERLAY_DURATION, 1.0, 0.0);
        }
        self.w.anim_seen.overlays = open;
        let hovered = self.w.hovered_tab;
        let hover_fades = self.w.focused
            && self
                .w
                .anim_seen
                .hover_settles_until
                .is_none_or(|until| now >= until);
        if hovered != self.w.anim_seen.hovered && !hover_fades {
            // A window in the background or one the pointer just left changes without a fade.
            self.w.anim_seen.hovered = hovered;
            self.w
                .anims
                .settle(|key| matches!(key, anim::Key::TabHover(_)));
        } else if hovered != self.w.anim_seen.hovered {
            let previous = std::mem::replace(&mut self.w.anim_seen.hovered, hovered);
            if let Some(id) = previous.filter(|id| self.tab_index(*id).is_some()) {
                self.w
                    .anims
                    .animate_to(anim::Key::TabHover(id), now, anim::TAB_DURATION, 0.0, 1.0);
            }
            if let Some(id) = hovered {
                self.w
                    .anims
                    .animate_to(anim::Key::TabHover(id), now, anim::TAB_DURATION, 1.0, 0.0);
            }
            begins = true;
        }
        let active = self.tab().id;
        if active != self.w.anim_seen.active {
            let previous = std::mem::replace(&mut self.w.anim_seen.active, active);
            if self.tab_index(previous).is_some() {
                self.w.anims.animate_to(
                    anim::Key::TabSelect(previous),
                    now,
                    anim::TAB_DURATION,
                    0.0,
                    1.0,
                );
            }
            self.w.anims.animate_to(
                anim::Key::TabSelect(active),
                now,
                anim::TAB_DURATION,
                1.0,
                0.0,
            );
            begins = true;
        }
        begins |= self.sync_tab_slides(now);
        // Turning the setting on is the moment to find out whether the system agrees.
        let switched_on = self.settings.general.animations && !animations_before;
        if begins || switched_on {
            self.check_system_animations(now)
        } else {
            Task::none()
        }
    }

    /// The tabs in the order the strip shows them, with where each is drawn (strip
    /// coordinates): their slots, except while a tab is dragged: then the strip shows the
    /// order of the drop and the dragged tab under the pointer.
    fn tab_slots(&self) -> Vec<(usize, f32)> {
        self.w.tab_slots()
    }

    /// While a tab is dragged (and when it is dropped), the tabs that change their place
    /// slide there instead of jumping; the dragged one follows the pointer directly.
    fn sync_tab_slides(&mut self, now: Instant) -> bool {
        let dragging = self.w.tab_drag.is_some_and(|drag| drag.is_active());
        let was_dragging = std::mem::replace(&mut self.w.anim_seen.dragging, dragging);
        // Nothing slides without a drag (this runs on every update).
        if !dragging && !was_dragging {
            self.w.anim_seen.slots.clear();
            return false;
        }
        let lifted = self
            .w
            .tab_drag
            .filter(|drag| drag.is_active())
            .map(|drag| drag.tab);
        let slots: Vec<(TabId, f32)> = self
            .tab_slots()
            .into_iter()
            .map(|(index, left)| (self.w.tabs[index].id, left))
            .collect();
        let mut before = std::mem::replace(&mut self.w.anim_seen.slots, slots);
        if !was_dragging {
            // The first frame of a drag: the tabs were at rest in their own slots.
            let layout = self.strip();
            before = self
                .w
                .tabs
                .iter()
                .enumerate()
                .map(|(index, tab)| (tab.id, layout.slot_left(index)))
                .collect();
        }
        let mut begins = false;
        for &(id, left) in &self.w.anim_seen.slots {
            let Some(&(_, old)) = before.iter().find(|(other, _)| *other == id) else {
                continue;
            };
            if old == left || lifted == Some(id) {
                continue;
            }
            let from = self.w.anims.value(anim::Key::TabShift(id), now, 0.0) + old - left;
            self.w
                .anims
                .animate_from(anim::Key::TabShift(id), now, anim::TAB_DURATION, from, 0.0);
            begins = true;
        }
        begins
    }

    /// The window's focus or the pointer left or came back: the tab hover ends (`clear`) or
    /// stays, at once and without a fade, and so does what follows right after (the pointer
    /// entering again).
    fn settle_hover(&mut self, clear: bool) {
        if clear {
            self.w.hovered_tab = None;
            self.w.anim_seen.hovered = None;
        }
        self.w
            .anims
            .settle(|key| matches!(key, anim::Key::TabHover(_)));
        self.w.anim_seen.hover_settles_until = Some(Instant::now() + HOVER_SETTLE);
    }

    /// Asks the system whether animations are allowed, in the background, unless
    /// that was done less than a minute ago.
    fn check_system_animations(&mut self, now: Instant) -> Task<Message> {
        if !anim::recheck_due(self.system_checked, now) {
            return Task::none();
        }
        self.system_checked = Some(now);
        Task::perform(updater::blocking(anim::read_system_setting), |answer| {
            Message::SystemAnimations(answer.ok().flatten())
        })
    }
}

/// How often the remembered layout is compared with the live one and the panes'
/// foreground processes are checked for ssh/tsh connections.
const HOUSEKEEPING_INTERVAL: Duration = Duration::from_secs(3);

/// Ticks for `Message::Housekeeping`; the first one comes after one interval.
fn housekeeping_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(HOUSEKEEPING_INTERVAL, || Message::Housekeeping)
}

fn secrets_reveal_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(std::time::Duration::from_secs(1), || {
        Message::Secrets(modules::secrets::app::Msg::RevealTick)
    })
}

fn secrets_ticks() -> impl iced::futures::Stream<Item = Message> {
    ticker::every(std::time::Duration::from_secs(5), || Message::SecretsTick)
}

impl Pane {
    /// The pane's name, else the host it was opened for, else empty: the label in the names of
    /// files saved from it.
    fn file_label(&self) -> String {
        self.name
            .clone()
            .or_else(|| self.host.clone())
            .unwrap_or_default()
    }

    /// The ssh host this pane is connected to: the one its shell runs in the foreground right
    /// now, else the host it was opened for.
    fn connected_host(&self) -> Option<&str> {
        self.connection
            .as_ref()
            .map(|seen| seen.host.as_str())
            .or(self.host.as_deref())
            .filter(|host| !host.is_empty())
    }

    /// Follows the program in the foreground of a shell pane at each wake-up (one `tcgetpgrp`;
    /// the command line is read until it shows an ssh/tsh connection). When it has ended
    /// and the shell is back, a pane without the shell integration's prompt marks gets the
    /// mouse, focus, cursor and screen modes the program left behind reset, and its kitty
    /// keyboard flags (with the marks the shell's prompt does it, see `shell_modes.rs`; the
    /// modes a line editor sets itself stay, it has set them again at its new prompt).
    /// Returns whether the program was an ssh/tsh connection.
    fn watch_foreground(&mut self) -> bool {
        if self.launched {
            return false;
        }
        match (self.session.shell_in_front(), self.foreground) {
            // Looked at again until it is a connection: the first look may come before the
            // program runs (the shell's child between fork and exec still reads as the shell)
            // or while a wrapper (`env`, a script) has yet to start ssh.
            (Some(false), None | Some(false)) => {
                self.foreground = Some(self.foreground_connection().is_some());
                false
            }
            (Some(true), Some(connection)) => {
                self.foreground = None;
                let marked = blocks::lock(self.session.blocks()).shell_modes().is_some();
                if !marked {
                    let mut term = self.session.term.lock();
                    let keep = shell_modes::snapshot(*term.mode())
                        - alacritty_terminal::term::TermMode::KITTY_KEYBOARD_PROTOCOL;
                    if shell_modes::restore(&mut term, Some(keep)) {
                        self.cache.clear();
                    }
                }
                connection
            }
            _ => false,
        }
    }

    /// Puts the terminal's modes back to the shell's state on request ("Reset terminal",
    /// see `shell_modes.rs`) and looks at the prompt again, so an ssh connection's
    /// `user@host` that stayed in the header goes.
    fn reset_terminal(&mut self, maximised: bool, metrics: CellMetrics) {
        let shell = blocks::lock(self.session.blocks()).shell_modes();
        shell_modes::restore(&mut self.session.term.lock(), shell);
        self.prompt.forget_label();
        self.follow_prompt(maximised, metrics);
        self.cache.clear();
    }

    /// The ssh/tsh connection its shell runs in the foreground right now (two small reads in
    /// /proc).
    fn foreground_connection(&self) -> Option<picker::Seen> {
        self.session
            .foreground_command()
            .and_then(|argv| picker::seen_connection(&argv))
    }

    /// The host its newest prompt shows, unless that is this computer.
    fn prompt_remote_host(&self) -> Option<&str> {
        self.prompt
            .current()
            .map(|identity| identity.host.as_str())
            .filter(|host| !snippet_scope::is_local_name(host, snippet_scope::local_hostname()))
    }

    fn new(id: PaneId, session: Session) -> Self {
        Self {
            id,
            session,
            cache: Cache::new(),
            title: String::new(),
            area: Size::ZERO,
            search: None,
            name: None,
            rename: None,
            launched: false,
            launch: None,
            shared: false,
            status: connection::Status::Running,
            live: false,
            host: None,
            note: None,
            info: Vec::new(),
            line: guard::LineBuffer::new(),
            ring: None,
            broadcast_excluded: false,
            connection: None,
            foreground: None,
            recording: None,
            auto_record: modules::case::evidence_app::AutoRecord::Idle,
            view_file: None,
            bookmarks: Default::default(),
            profile: None,
            prompt: userhost::Tracker::default(),
            prompt_due: false,
            done_watch: None,
            blocks: modules::blocks::app::PaneBlocks::default(),
            origin: std::cell::Cell::new(None),
            bell_at: None,
            progress: None,
            zoom: 0,
            own_metrics: None,
            tunnel: None,
            net_warning: None,
            editor: None,
            tmux: None,
            vpn: None,
            git: git_app::PaneGit::default(),
            checks: modules::checks::app::PaneChecks::default(),
            agent: modules::agents::detect::PaneAgent::default(),
            plugin_view: None,
            foreign: None,
        }
    }

    /// Whether the pane is the console of an SSH tunnel: never in a broadcast, the session or a
    /// layout, and plugins and rules leave it alone.
    fn is_tunnel(&self) -> bool {
        self.tunnel.is_some()
    }

    /// Whether the pane runs a local shell: neither a host pane nor a tunnel's console.
    fn is_local_shell(&self) -> bool {
        self.launch.is_none() && !self.is_tunnel() && !self.is_content_only()
    }

    /// The cell size the pane is drawn in: its own (zoomed with Ctrl+mouse wheel), else the
    /// window's `global` one.
    fn metrics(&self, global: CellMetrics) -> CellMetrics {
        self.own_metrics.unwrap_or(global)
    }

    /// Whether the header row above the canvas is shown: with a name or while
    /// renaming, for a live pane (its mark), while its output is recorded (the "REC"
    /// pill), while it takes part in a broadcast (the broadcast pill), while it is the
    /// `maximised` pane of its tab (that pill), once a prompt showed a `user@host` (it
    /// stays, so the terminal does not change size with every prompt), and while its host
    /// has a note, while its folder has Git info, and while it has a VPN.
    fn has_strip(&self, maximised: bool) -> bool {
        self.name.is_some()
            || self.rename.is_some()
            || self.live
            || self.session.is_recording()
            || self.ring.is_some()
            || maximised
            // What the user took out of the header (customise mode) asks no room.
            || (self.prompt.header_row() && panename::HeaderItem::UserHost.is_placed())
            || (self.note.is_some() && panename::HeaderItem::Note.is_placed())
            || (self.git.info.is_some() && panename::HeaderItem::Git.is_placed())
            || self.vpn.is_some()
            || (self.checks.shows() && panename::HeaderItem::Badges.is_placed())
    }

    /// Makes `change` to the pane (`maximised`: it is the maximised pane of its tab), which
    /// may add or remove its header row, and adapts the terminal's size to that.
    fn change_strip<R>(
        &mut self,
        maximised: bool,
        metrics: CellMetrics,
        change: impl FnOnce(&mut Pane) -> R,
    ) -> R {
        let had_strip = self.has_strip(maximised);
        let result = change(self);
        self.strip_changed(had_strip, maximised, metrics);
        result
    }

    /// Looks at the newest prompt after output (see `userhost.rs`); a changed label or pill
    /// redraws, and the first `user@host` brings the header row.
    /// The GUI never waits for the terminal here: while the PTY thread holds it, the look is
    /// left for later (`prompt_due`).
    fn follow_prompt(&mut self, maximised: bool, metrics: CellMetrics) {
        let had_strip = self.has_strip(maximised);
        if self.look_at_prompt() {
            self.cache.clear();
        }
        if had_strip != self.has_strip(maximised) {
            self.strip_changed(had_strip, maximised, metrics);
            // The new row resized the grid (see `resize_grid`); a look the busy terminal
            // put off is made now.
            if self.prompt_due {
                self.look_at_prompt();
            }
        }
    }

    /// The command of `done_watch` ended (its prompt came back): how long it ran. Ends the
    /// watch.
    fn prompt_back(&mut self, now: Instant) -> Option<Duration> {
        // A prompt the shell integration marked reports the end of its commands itself: a
        // watch left from an unmarked prompt (a remote shell that ended) is over.
        if self.done_watch.is_some() && self.prompt.at_marked_prompt() {
            self.done_watch = None;
            return None;
        }
        let duration =
            self.done_watch?
                .ended(self.prompt.fresh(), self.prompt.prompt_count(), now)?;
        self.done_watch = None;
        Some(duration)
    }

    /// One look at the prompt (see `follow_prompt`): whether anything changed. A busy
    /// terminal leaves it for later.
    fn look_at_prompt(&mut self) -> bool {
        let Some(term) = self.session.term.try_lock_unfair() else {
            self.prompt_due = true;
            return false;
        };
        self.prompt_due = false;
        let before = self.prompt.prompt_count();
        let changed = self.prompt.refresh(&term, self.session.blocks());
        modules::blocks::app::prompt_looked_at(
            &mut self.blocks,
            &self.prompt,
            self.session.blocks(),
            &term,
            before,
        );
        changed
    }

    /// The header row appeared or disappeared (`had_strip` before, now as `has_strip(maximised)`
    /// says): the drawing area changes by its height. The canvas reports the exact size
    /// on the next draw; adapting right away keeps the shell's size correct without waiting for that.
    fn strip_changed(&mut self, had_strip: bool, maximised: bool, metrics: CellMetrics) {
        let metrics = self.metrics(metrics);
        self.cache.clear();
        if had_strip == self.has_strip(maximised) || self.area.width < 1.0 || self.area.height < 1.0
        {
            return;
        }
        let delta = if had_strip {
            panename::strip_height()
        } else {
            -panename::strip_height()
        };
        self.area.height = (self.area.height + delta).max(1.0);
        self.fit_grid(metrics);
    }

    /// Resizes the grid (and tells the shell) when the pane's area at `metrics` (the pane's own,
    /// see `Pane::metrics`) holds another grid than the session has.
    fn fit_grid(&mut self, metrics: CellMetrics) {
        // tmux decides the size of a tmux pane (see `tmux_app.rs`).
        if self.tmux.is_some() {
            return;
        }
        let grid = grid_size(self.area, metrics);
        let current = self.session.window_size();
        if (grid.columns, grid.lines)
            != (
                usize::from(current.num_cols),
                usize::from(current.num_lines),
            )
        {
            self.resize_grid(grid, metrics);
        }
    }

    /// Adapts the grid to a changed cell size (zoom) and reports it to the shell.
    /// Without a known area (never been visible) the previous grid size serves as the area.
    fn apply_metrics(&mut self, old: CellMetrics, new: CellMetrics) {
        // tmux decides the size of a tmux pane (see `tmux_app.rs`).
        if self.tmux.is_some() {
            self.cache.clear();
            return;
        }
        let current = self.session.window_size();
        let area = if self.area.width >= 1.0 && self.area.height >= 1.0 {
            self.area
        } else {
            Size::new(
                f32::from(current.num_cols) * old.width,
                f32::from(current.num_lines) * old.height,
            )
        };
        self.resize_grid(grid_size(area, new), new);
        self.cache.clear();
    }

    /// Gives the grid a new size and reports it to the shell. A resize rewraps the lines and
    /// renumbers them; an open search must find its matches again right away, not only with
    /// the next output. The prompt is looked at right before and right after it, with the
    /// terminal locked throughout (`userhost::Tracker::before_resize`): a prompt of several
    /// rows keeps its coloured `user@host`, and no output can come in between.
    fn resize_grid(&mut self, grid: GridSize, metrics: CellMetrics) {
        if self.prompt.header_row() {
            let blocks = Arc::clone(self.session.blocks());
            let prompt = &mut self.prompt;
            let mut changed = false;
            self.session
                .resize_watched(grid, cell_pixels(metrics), |term, resized| {
                    changed |= if resized {
                        prompt.refresh(term, &blocks)
                    } else {
                        prompt.before_resize(term, &blocks)
                    };
                });
            self.prompt_due = false;
            if changed {
                self.cache.clear();
            }
        } else {
            self.session.resize(grid, cell_pixels(metrics));
        }
        if let Some(search) = &mut self.search {
            search.reflowed(&self.session.term.lock());
        }
    }
}

/// What the app hears of an event of a terminal; `None` for those it ignores.
fn term_event(event: Event) -> Option<TermEvent> {
    Some(match event {
        Event::Wakeup => TermEvent::Wakeup,
        Event::Title(title) => TermEvent::Title(title),
        Event::ResetTitle => TermEvent::ResetTitle,
        Event::PtyWrite(text) => TermEvent::PtyWrite(text),
        Event::ColorRequest(index, format) => TermEvent::ColorRequest(index, format),
        Event::TextAreaSizeRequest(format) => TermEvent::TextAreaSizeRequest(format),
        Event::ChildExit(status) => TermEvent::Exit(status.code()),
        Event::Bell => TermEvent::Bell,
        Event::Exit => TermEvent::Exit(None),
        _ => return None,
    })
}

/// `Auto` follows the system language.
fn apply_language(setting: config::LanguageSetting) {
    i18n::set_language(match setting {
        // Tests must not depend on the locale of the machine they run on.
        config::LanguageSetting::Auto if cfg!(test) => i18n::Lang::En,
        config::LanguageSetting::Auto => i18n::detect_system_language(),
        config::LanguageSetting::English => i18n::Lang::En,
        config::LanguageSetting::German => i18n::Lang::De,
    });
}

/// Tab title until the shell has set one: the shell's name from `$SHELL`.
fn fallback_title() -> String {
    std::env::var("SHELL")
        .ok()
        .and_then(|path| path.rsplit('/').next().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| APP_TITLE.to_owned())
}

/// Cell size in whole pixels for the PTY size report.
fn cell_pixels(metrics: CellMetrics) -> (u16, u16) {
    (metrics.width as u16, metrics.height as u16)
}

/// What `render` works out once per frame for all panes of the shown tab.
struct PaneCtx {
    /// The tab has more than one pane.
    several: bool,
    /// "Connect all" in the bar of a disconnected pane: in a group, or with several in the tab.
    connect_all: bool,
    now: Instant,
    /// The pane being dragged by its name, in this tab.
    dragged: Option<panedrag::Drag>,
    /// Its name: every pane of the tab gets the drop overlay with it.
    dragged_name: Option<String>,
    show_user_host: bool,
}

/// A file (or folder) Patina saves to and watches for outside changes.
struct WatchedFile {
    /// `None` disables saving and watching (tests).
    path: Option<PathBuf>,
    /// State after our last read or write (to spot outside changes).
    stamp: Option<config::Stamp>,
    /// Backups of the file written by this process (see `config::save`).
    backups: config::Backups,
}

impl WatchedFile {
    /// Watches `path` from its state now on.
    fn new(path: Option<PathBuf>) -> Self {
        let stamp = path.as_deref().and_then(config::stamp_of);
        Self {
            path,
            stamp,
            backups: config::Backups::default(),
        }
    }

    /// Whether the file was changed on disk since our last read or write (a file that is gone
    /// does not count: the next save simply writes it again).
    fn edited_on_disk(&self) -> bool {
        self.path
            .as_deref()
            .and_then(config::stamp_of)
            .is_some_and(|now| Some(now) != self.stamp)
    }

    /// The path when the file changed since our last read or write (also when it is gone); its
    /// state now counts as seen then.
    fn take_change(&mut self) -> Option<PathBuf> {
        let path = self.path.clone()?;
        let stamp = config::stamp_of(&path);
        if stamp == self.stamp {
            return None;
        }
        self.stamp = stamp;
        Some(path)
    }

    /// Our own write: the file's state now counts as seen.
    fn mark_saved(&mut self) {
        self.stamp = self.path.as_deref().and_then(config::stamp_of);
    }
}

/// What became of a save of a file the user may also edit by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileSave {
    Written,
    /// The file had changed on disk: it was read again instead (the change is to be repeated).
    Reloaded,
    /// It could not be written (a notice says why).
    Failed,
}

/// The key a press stands for (see `keys::effective_key`); Ctrl+Shift+? is the Help key
/// (see `keyhelp::is_help_chord`).
fn pressed_key(
    key: Key,
    modified_key: Key,
    physical: keyboard::key::Physical,
    location: keyboard::Location,
    modifiers: Modifiers,
) -> Key {
    if keyhelp::is_help_chord(&modified_key, modifiers) {
        return Key::Named(Named::Help);
    }
    keys::effective_key(key, modified_key, physical, location, modifiers)
}

/// The notice for a split the layout's depth limit refuses.
fn split_too_deep() -> String {
    i18n::fill(
        tr("This pane cannot be split any further: the layout is nested {depth} levels deep."),
        &[("depth", &(patina_layout::MAX_DEPTH - 1).to_string())],
    )
}

/// Half the grid of `session` along `axis` (at least the smallest grid), for the pane a split
/// adds beside it.
fn half_grid(session: &Session, axis: Axis) -> GridSize {
    let current = session.window_size();
    let (columns, lines) = (
        usize::from(current.num_cols),
        usize::from(current.num_lines),
    );
    match axis {
        Axis::Horizontal => GridSize {
            columns,
            lines: (lines / 2).max(MIN_LINES),
        },
        Axis::Vertical => GridSize {
            columns: (columns / 2).max(MIN_COLUMNS),
            lines,
        },
    }
}

/// The grid size of `session` (at least the smallest grid), for panes that start beside it.
fn grid_size_of(session: &Session) -> GridSize {
    let current = session.window_size();
    GridSize {
        columns: usize::from(current.num_cols).max(MIN_COLUMNS),
        lines: usize::from(current.num_lines).max(MIN_LINES),
    }
}

/// The notice for hosts that `open_hosts` skips because their names are not valid.
fn skipped_hosts_text(count: usize) -> String {
    i18n::count_text(
        count,
        "1 host was skipped because its name is not valid.",
        "{count} hosts were skipped because their names are not valid.",
    )
}

/// Grid cells that fit into an area.
fn grid_size(area: Size, metrics: CellMetrics) -> GridSize {
    GridSize {
        columns: ((area.width / metrics.width) as usize).max(MIN_COLUMNS),
        lines: ((area.height / metrics.height) as usize).max(MIN_LINES),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::index::{Column, Line, Point, Side};
    use alacritty_terminal::selection::SelectionType;
    use iced::keyboard::key::{Code, NativeCode, Physical};
    use iced::keyboard::Location;

    use super::*;
    use crate::config::{MAX_FONT_SIZE, MIN_FONT_SIZE};

    use crate::test_env::{app, app_with_config};

    use crate::test_env::key_press as press;

    #[test]
    fn the_end_skips_the_exit_destructors_of_c_libraries() {
        const CHILD: &str = "PATINA_TEST_END";
        extern "C" fn destructor() {
            let text = b"exit destructor ran";
            // SAFETY: writes a static buffer to stderr.
            unsafe { libc::write(2, text.as_ptr().cast(), text.len()) };
        }
        if let Some(how) = std::env::var_os(CHILD) {
            // SAFETY: registers a function without state; it only writes to stderr.
            unsafe { libc::atexit(destructor) };
            if how == "exit" {
                std::process::exit(0);
            }
            end_now(Ok(()));
        }
        let run = |how: &str| {
            let exe = std::env::current_exe().expect("the path of the test binary");
            std::process::Command::new(exe)
                .args([
                    "tests::the_end_skips_the_exit_destructors_of_c_libraries",
                    "--exact",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env(CHILD, how)
                .output()
                .expect("the test binary runs")
        };
        // The check sees a destructor: a plain exit runs it.
        let plain = run("exit");
        assert!(String::from_utf8_lossy(&plain.stderr).contains("exit destructor ran"));
        let end = run("end");
        let stderr = String::from_utf8_lossy(&end.stderr);
        assert_eq!(end.status.code(), Some(0), "{stderr}");
        assert!(!stderr.contains("exit destructor ran"), "{stderr}");
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            let _ = app.update(press(
                Key::Character(s.as_str().into()),
                Modifiers::empty(),
                Some(&s),
            ));
        }
    }

    fn enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
    }

    fn chord(app: &mut App, letter: &str) {
        let _ = app.update(press(
            Key::Character(letter.into()),
            Modifiers::CTRL | Modifiers::SHIFT,
            None,
        ));
    }

    /// Ctrl+Shift+B and Enter on the broadcast menu's default row: starts or stops the
    /// broadcast of the tab (or its group), like the shortcut did before it had a menu.
    fn toggle_broadcast(app: &mut App) {
        chord(app, "B");
        assert!(
            app.w.broadcast_menu.is_some(),
            "the shortcut opens the menu"
        );
        enter(app);
        assert!(app.w.broadcast_menu.is_none());
    }

    fn alt_arrow(app: &mut App, named: Named) {
        let _ = app.update(press(Key::Named(named), Modifiers::ALT, None));
    }

    fn screen(app: &App) -> String {
        app.focused().session.visible_text()
    }

    /// A line with the output `output` (lines with the typed command do not count).
    fn has_output(app: &App, output: &str) -> bool {
        screen(app)
            .lines()
            .any(|l| l.ends_with(output) && !l.contains("echo"))
    }

    fn wait_for(app: &App, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if has_output(app, needle) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    fn offer(kind: updater::InstallKind, with_asset: bool) -> updater::Available {
        updater::Available {
            tag: "v9.9.9".into(),
            version: "9.9.9".into(),
            kind,
            asset: with_asset.then(|| updater::Asset {
                name: "patina_9.9.9_amd64.deb".into(),
                url: "https://example.invalid/p".into(),
                signature_url: "https://example.invalid/p.minisig".into(),
            }),
        }
    }

    #[test]
    fn crash_hint_shows_the_report_and_closing_it_is_remembered() {
        let dir = crate::test_dir::TempDir::missing("crash-hint");
        let report = crashlog::write_report(&dir, 1_797_909_300, "report").unwrap();
        let mut app = app();
        // Tests never look into the real state directory.
        assert!(app.crash_hint.is_none() && app.crash_banner().is_none());
        app.crash_hint = crashlog::pending(&dir);
        assert_eq!(app.crash_hint.as_deref(), Some(report.as_path()));
        assert!(app.crash_banner().is_some());
        // Copying keeps the hint; closing hides it and remembers the report as seen.
        let _ = app.update(Message::CrashHintCopy);
        assert!(app.crash_hint.is_some());
        // The copy goes the masked way (the path names the user in presentation mode).
        let copied = app.present.copies.borrow().last().cloned();
        assert_eq!(copied.as_deref(), report.to_str());
        let _ = app.update(Message::CrashHintDismiss);
        assert!(app.crash_hint.is_none() && app.crash_banner().is_none());
        assert_eq!(crashlog::pending(&dir), None);
        // Closing twice, or without a hint, does nothing.
        let _ = app.update(Message::CrashHintDismiss);
        let _ = app.update(Message::CrashHintCopy);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_banner_follows_the_users_choice() {
        let mut app = app();
        assert!(app.update_banner().is_none());

        // An offer appears; "Later" hides it and remembers the version.
        let deb = offer(updater::InstallKind::Deb, true);
        let _ = app.update(Message::UpdateFound(deb.clone()));
        assert_eq!(app.update, UpdateState::Available(deb.clone()));
        assert!(app.update_banner().is_some());
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        // The daily check does not show the same version again.
        let _ = app.update(Message::UpdateFound(deb));
        assert_eq!(app.update, UpdateState::Idle);

        // Without self-update (e.g. Arch) there is only the notice; accepting does nothing.
        let arch = offer(updater::InstallKind::Arch, false);
        app.update_dismissed = None;
        let _ = app.update(Message::UpdateFound(arch.clone()));
        let _ = app.update(Message::UpdateAccept);
        assert_eq!(app.update, UpdateState::Available(arch));
        let _ = app.update(Message::UpdateDismiss);

        // Installed from the Patina repository: the notice names the package manager.
        let repo = offer(updater::InstallKind::Repo(updater::RepoTool::Apt), false);
        app.update_dismissed = None;
        let _ = app.update(Message::UpdateFound(repo.clone()));
        let _ = app.update(Message::UpdateAccept);
        assert_eq!(app.update, UpdateState::Available(repo.clone()));
        assert!(repo.manual_hint().contains("apt"));
        assert!(app.update_banner().is_some());
        let _ = app.update(Message::UpdateDismiss);

        // The Arch package of the release offers "Update now" like a .deb.
        let pacman = offer(updater::InstallKind::Pacman, true);
        assert!(pacman.installable());
        app.update_dismissed = None;
        let _ = app.update(Message::UpdateFound(pacman.clone()));
        assert_eq!(app.update, UpdateState::Available(pacman));
        assert!(app.update_banner().is_some());
        let _ = app.update(Message::UpdateDismiss);

        // While installing, "Close" has no effect; the result replaces the state.
        app.update = UpdateState::Installing(offer(updater::InstallKind::Deb, true));
        let _ = app.update(Message::UpdateDismiss);
        assert!(matches!(app.update, UpdateState::Installing(_)));
        let _ = app.update(Message::UpdateFinished(Err("broken".into())));
        assert_eq!(app.update, UpdateState::Failed("broken".into()));
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        let _ = app.update(Message::UpdateFinished(Ok("9.9.9".into())));
        assert_eq!(app.update, UpdateState::Installed("9.9.9".into()));
    }

    #[test]
    fn installed_update_is_not_offered_again() {
        let mut app = app();
        let deb = offer(updater::InstallKind::Deb, true);
        let _ = app.update(Message::UpdateFound(deb.clone()));
        // Pretend the install started and succeeded (no real download in tests).
        app.update = UpdateState::Installing(deb.clone());
        let _ = app.update(Message::UpdateFinished(Ok("9.9.9".into())));
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        // The running binary is still the old one; the daily check finds 9.9.9 again.
        let _ = app.update(Message::UpdateFound(deb));
        assert_eq!(app.update, UpdateState::Idle);
        let mut older = offer(updater::InstallKind::Deb, true);
        older.version = "9.9.8".into();
        let _ = app.update(Message::UpdateFound(older));
        assert_eq!(app.update, UpdateState::Idle);
        // A release newer than the installed one is offered.
        let mut newer = offer(updater::InstallKind::Deb, true);
        newer.version = "9.10.0".into();
        let _ = app.update(Message::UpdateFound(newer.clone()));
        assert_eq!(app.update, UpdateState::Available(newer));
    }

    #[test]
    fn manual_update_check_reports_inline_and_opens_the_banner() {
        use update_check::ManualCheck;
        let mut app = app();
        // Not allowed (debug builds, PATINA_NO_UPDATE=1): nothing happens. The tasks below
        // are never run: no network in tests.
        let _ = app.start_update_check(false);
        assert_eq!(app.update_check, ManualCheck::Idle);
        let _ = app.start_update_check(true);
        assert_eq!(app.update_check, ManualCheck::Checking);
        let _ = app.start_update_check(true);
        assert_eq!(app.update_check, ManualCheck::Checking, "one at a time");
        let _ = app.update(Message::UpdateCheckDone(Ok(None)));
        assert_eq!(app.update_check, ManualCheck::UpToDate);
        assert_eq!(app.update, UpdateState::Idle);

        // "Later" was chosen for a version: asking again shows it in the banner.
        let deb = offer(updater::InstallKind::Deb, true);
        let _ = app.update(Message::UpdateFound(deb.clone()));
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        assert_eq!(app.update, UpdateState::Available(deb.clone()));
        assert_eq!(app.update_check, ManualCheck::Found(deb.clone()));
        // "Later" closes the banner: the line no longer points to it.
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(app.update, UpdateState::Idle);
        assert_eq!(
            app.update_check,
            ManualCheck::FoundWithoutBanner(deb.clone())
        );
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        assert_eq!(app.update_check, ManualCheck::Found(deb.clone()));
        // "Update now" (its task is never run): the banner shows the progress, the line no
        // pointer. A failed update is replaced by the next offer the user asks for.
        let _ = app.update(Message::UpdateAccept);
        assert_eq!(app.update, UpdateState::Installing(deb.clone()));
        assert_eq!(
            app.update_check,
            ManualCheck::FoundWithoutBanner(deb.clone())
        );
        let _ = app.update(Message::UpdateFinished(Err("broken".into())));
        assert_eq!(app.update, UpdateState::Failed("broken".into()));
        assert_eq!(
            app.update_check,
            ManualCheck::FoundWithoutBanner(deb.clone())
        );
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        assert_eq!(app.update, UpdateState::Available(deb.clone()));
        assert_eq!(app.update_check, ManualCheck::Found(deb.clone()));
        // While installing, the banner stays as it is and the line does not point to it.
        app.update = UpdateState::Installing(deb.clone());
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        assert!(matches!(app.update, UpdateState::Installing(_)));
        assert_eq!(
            app.update_check,
            ManualCheck::FoundWithoutBanner(deb.clone())
        );
        let status = app.update_check.status().unwrap_or_default();
        assert!(!status.contains("Update now"), "{status}");
        let _ = app.update(Message::UpdateCheckDone(Err("offline".into())));
        assert_eq!(app.update_check, ManualCheck::Failed("offline".into()));
        assert!(matches!(app.update, UpdateState::Installing(_)));
        // The install finishes; a check for an even newer version replaces "Restart".
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        let _ = app.update(Message::UpdateFinished(Ok("9.9.9".into())));
        assert_eq!(app.update_check, ManualCheck::Installed("9.9.9".into()));
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(deb.clone()))));
        assert_eq!(app.update, UpdateState::Installed("9.9.9".into()));
        assert_eq!(app.update_check, ManualCheck::Installed("9.9.9".into()));
        let mut newer = deb;
        newer.version = "9.10.0".into();
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(newer.clone()))));
        assert_eq!(app.update, UpdateState::Available(newer.clone()));
        assert_eq!(app.update_check, ManualCheck::Found(newer));
        let _ = app.update(Message::UpdateDismiss);

        // The dialog shows the state; opening it forgets a finished check.
        let shown = |app: &App| {
            app.settings_dialog
                .as_ref()
                .map(|_| app.update_check.clone())
        };
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        assert_eq!(app.update_check, ManualCheck::Idle);
        assert_eq!(shown(&app), Some(ManualCheck::Idle));
        // The button of a debug build does nothing.
        let _ = app.update(Message::Settings(settings_ui::Message::CheckUpdatesNow));
        assert_eq!(shown(&app), Some(ManualCheck::Idle));
        let _ = app.start_update_check(true);
        assert_eq!(shown(&app), Some(ManualCheck::Checking));
        // A running check survives closing and opening the dialog.
        let _ = app.update(Message::Settings(settings_ui::Message::Close));
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        assert_eq!(shown(&app), Some(ManualCheck::Checking));
        let _ = app.update(Message::UpdateCheckDone(Ok(None)));
        assert_eq!(shown(&app), Some(ManualCheck::UpToDate));
        // The line in the open dialog follows the banner too (9.9.9 is installed above).
        let mut later = offer(updater::InstallKind::Deb, true);
        later.version = "9.11.0".into();
        let _ = app.update(Message::UpdateCheckDone(Ok(Some(later.clone()))));
        assert_eq!(shown(&app), Some(ManualCheck::Found(later.clone())));
        let _ = app.update(Message::UpdateDismiss);
        assert_eq!(shown(&app), Some(ManualCheck::FoundWithoutBanner(later)));
    }

    #[test]
    fn embedded_window_icon_decodes() {
        assert!(window_icon().is_some());
    }

    #[test]
    fn typed_keys_reach_the_shell() {
        let mut app = app();
        type_text(&mut app, "echo ab-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "ab-42"), "{}", screen(&app));
    }

    #[test]
    fn ctrl_c_interrupts_a_running_command() {
        let mut app = app();
        // The Ctrl+C below must not reach a shell that is still starting.
        wait_until_started(&app, &[app.focused().id]);
        type_text(&mut app, "sleep 30");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        // The shell is back with a fresh prompt.
        ctrl_c(&mut app);
        type_text(&mut app, "echo after-ok");
        enter(&mut app);
        assert!(wait_for(&app, "after-ok"), "{}", screen(&app));
    }

    #[test]
    fn paste_sends_all_lines() {
        let mut app = app();
        let _ = app.update(Message::Paste(Some("echo p-one\necho p-two\n".to_owned())));
        assert!(wait_for(&app, "p-two"), "{}", screen(&app));
        assert!(has_output(&app, "p-one"), "{}", screen(&app));
    }

    #[test]
    fn double_click_selects_a_word_and_typing_clears_it() {
        let mut app = app();
        type_text(&mut app, "echo word-xyz");
        enter(&mut app);
        assert!(wait_for(&app, "word-xyz"));
        // The same test `has_output` uses: the output line, not the echoed command.
        let shown = screen(&app);
        let (row, line) = shown
            .lines()
            .enumerate()
            .find(|(_, l)| l.ends_with("word-xyz") && !l.contains("echo"))
            .unwrap();
        let column = line.chars().count() - "word-xyz".len() + 2;

        let point = Point::new(Line(row as i32), Column(column));
        let _ = app.update(Message::View(
            1,
            ViewEvent::Select(Selecting::Start {
                kind: SelectionType::Semantic,
                point,
                side: Side::Left,
            }),
        ));
        assert_eq!(
            app.focused().session.selection_text().as_deref(),
            Some("word-xyz")
        );

        type_text(&mut app, "x");
        assert_eq!(app.focused().session.selection_text(), None);
    }

    #[test]
    fn split_focus_and_close() {
        let mut app = app();
        let first = app.tab().focus();
        type_text(&mut app, "echo first-out");
        enter(&mut app);
        assert!(wait_for(&app, "first-out"));

        // Ctrl+Shift+O: split below, the focus moves to the new pane.
        chord(&mut app, "O");
        assert_eq!(app.tab().panes.len(), 2);
        let second = app.tab().focus();
        assert_ne!(first, second);
        type_text(&mut app, "echo second-out");
        enter(&mut app);
        assert!(wait_for(&app, "second-out"));
        assert!(
            !screen(&app).contains("first-out"),
            "the new pane has its own screen"
        );

        // Alt+Up/Down changes the focus; towards an edge nothing happens.
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.tab().focus(), first);
        alt_arrow(&mut app, Named::ArrowUp);
        assert_eq!(app.tab().focus(), first);
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.tab().focus(), first);
        alt_arrow(&mut app, Named::ArrowDown);
        assert_eq!(app.tab().focus(), second);

        // Ctrl+Shift+E splits beside; left/right change the focus.
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 3);
        let third = app.tab().focus();
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.tab().focus(), second);
        alt_arrow(&mut app, Named::ArrowRight);
        assert_eq!(app.tab().focus(), third);

        // Ctrl+Shift+W closes the focused pane, the focus goes to the neighbour.
        chord(&mut app, "W");
        assert_eq!(app.tab().panes.len(), 2);
        assert_eq!(app.tab().focus(), second);
    }

    #[test]
    fn exit_in_the_shell_closes_only_that_pane() {
        let mut app = app();
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 2);
        let closed = app.focused().id;
        let _ = app.update(Message::Term(closed, TermEvent::Exit(None)));
        assert_eq!(app.tab().panes.len(), 1);
        assert_ne!(app.focused().id, closed);
        // Another event from the already closed pane is ignored.
        let _ = app.update(Message::Term(closed, TermEvent::Exit(None)));
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn click_focuses_a_pane() {
        let mut app = app();
        let first = app.tab().focus();
        let first_id = app.focused().id;
        chord(&mut app, "E");
        assert_ne!(app.tab().focus(), first);
        let point = Point::new(Line(0), Column(0));
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::Select(Selecting::Start {
                kind: SelectionType::Simple,
                point,
                side: Side::Left,
            }),
        ));
        assert_eq!(app.tab().focus(), first);
    }

    fn named_key(app: &mut App, named: Named, modifiers: Modifiers) {
        let _ = app.update(press(Key::Named(named), modifiers, None));
    }

    fn tab_ids(app: &App) -> Vec<TabId> {
        app.w.tabs.iter().map(|tab| tab.id).collect()
    }

    fn set_title(app: &mut App, pane: PaneId, title: &str) {
        let _ = app.update(Message::Term(pane, TermEvent::Title(title.to_owned())));
    }

    #[test]
    fn hosts_with_invalid_names_are_never_started() {
        let mut app = app();
        let host = |name: &str| hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        };
        let before = app.w.tabs.len();
        let _ = app.open_hosts(
            "x".to_owned(),
            vec![host("-oProxyCommand=evil"), host("a b")],
            Some("-l".to_owned()),
        );
        assert_eq!(app.w.tabs.len(), before);
        assert_eq!(app.w.tabs[app.w.active].panes.len(), 1);
        assert!(app
            .notices
            .contains(&"2 hosts were skipped because their names are not valid.".to_owned()));
        // One skipped host is named in the singular.
        let _ = app.open_hosts("y".to_owned(), vec![host("-bad")], None);
        assert!(app
            .notices
            .contains(&"1 host was skipped because its name is not valid.".to_owned()));
        i18n::set_language(i18n::Lang::De);
        let german = skipped_hosts_text(1);
        i18n::set_language(i18n::Lang::En);
        assert_eq!(
            german,
            "1 Host wurde übersprungen, weil sein Name ungültig ist."
        );
    }

    #[test]
    fn new_tab_opens_in_the_working_directory_of_the_active_pane() {
        let mut app = app();
        type_text(&mut app, "cd /usr");
        enter(&mut app);
        let end = Instant::now() + Duration::from_secs(5);
        while app.focused().session.working_directory() != Some("/usr".into())
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        chord(&mut app, "T");
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.w.active, 1);
        assert_ne!(app.w.tabs[0].id, app.w.tabs[1].id);
        let end = Instant::now() + Duration::from_secs(5);
        while app.focused().session.working_directory() != Some("/usr".into())
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            app.focused().session.working_directory(),
            Some("/usr".into())
        );
        // Pane IDs are unique across tabs.
        assert_ne!(
            app.w.tabs[0].panes.iter().next().unwrap().1.id,
            app.focused().id
        );
    }

    #[test]
    fn ctrl_page_keys_switch_tabs_cyclically_and_stay_away_from_the_shell() {
        let keymap = Keymap::default();
        assert_eq!(
            keymap.action_for_chord(&Key::Named(Named::PageUp), Modifiers::CTRL, None),
            Some(Action::PrevTab)
        );
        assert_eq!(
            keymap.action_for_chord(&Key::Named(Named::PageDown), Modifiers::CTRL, None),
            Some(Action::NextTab)
        );
        assert!(keymap
            .action_for_chord(&Key::Named(Named::PageUp), Modifiers::empty(), None)
            .is_none());

        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        assert_eq!(app.w.active, 2);
        named_key(&mut app, Named::PageDown, Modifiers::CTRL);
        assert_eq!(app.w.active, 0, "the first tab follows the last one");
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.w.active, 2, "the last tab precedes the first one");
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.w.active, 1);

        // Nothing was sent to the shell: a marker is the first output.
        type_text(&mut app, "echo marker-$((1+1))");
        enter(&mut app);
        assert!(wait_for(&app, "marker-2"), "{}", screen(&app));
        assert!(
            !screen(&app).contains("[5~") && !screen(&app).contains("[6~"),
            "{}",
            screen(&app)
        );
    }

    #[test]
    fn ctrl_shift_page_keys_move_the_active_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        let moved = app.tab().id;
        assert_eq!(moved, ids[2]);

        let both = Modifiers::CTRL | Modifiers::SHIFT;
        named_key(&mut app, Named::PageUp, both);
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2], ids[1]]);
        assert_eq!(app.tab().id, moved, "the moved tab stays active");
        named_key(&mut app, Named::PageUp, both);
        named_key(&mut app, Named::PageUp, both);
        assert_eq!(
            tab_ids(&app),
            vec![ids[2], ids[0], ids[1]],
            "no wrap-around at the edge"
        );
        assert_eq!(app.w.active, 0);
        named_key(&mut app, Named::PageDown, both);
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2], ids[1]]);
        assert_eq!(app.w.active, 1);
    }

    #[test]
    fn search_field_is_refocused_when_its_tab_is_shown_again() {
        let mut app = app();
        chord(&mut app, "F");
        let search_id = app
            .focused()
            .search
            .as_ref()
            .expect("search bar open")
            .id
            .clone();
        assert_eq!(app.search_focus_target(), Some(search_id.clone()));

        // A new tab has no search bar; going back must target the old one again.
        let state_before = app.tab_view_state();
        chord(&mut app, "T");
        assert_ne!(
            app.tab_view_state(),
            state_before,
            "switching changes the tracked state"
        );
        assert_eq!(app.search_focus_target(), None);
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.tab_view_state().0, state_before.0);
        assert_eq!(app.search_focus_target(), Some(search_id));
    }

    #[test]
    fn tab_strip_follows_the_active_tab() {
        let mut app = app();
        app.w.window_width = 600.0;
        for _ in 0..9 {
            chord(&mut app, "T");
        }
        let layout = app.strip();
        assert!(layout.content > layout.viewport, "the tabs no longer fit");
        // The newly created last tab was scrolled into view.
        assert_eq!(app.w.tab_scroll, layout.content - layout.viewport);
        // Back to the first tab: scrolled to the start.
        for _ in 0..9 {
            named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        }
        assert_eq!(app.w.active, 0);
        assert_eq!(app.w.tab_scroll, 0.0);
        // The mouse wheel scrolls within the range.
        let _ = app.update(Message::Title(titlebar::Event::Wheel(
            iced::mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
        )));
        assert!(app.w.tab_scroll > 0.0);
        let _ = app.update(Message::Title(titlebar::Event::Wheel(
            iced::mouse::ScrollDelta::Lines { x: 0.0, y: 1000.0 },
        )));
        assert_eq!(app.w.tab_scroll, 0.0);
    }

    /// Window x of a position in the tab strip (the strip is not scrolled).
    fn strip_window_x(strip: f32) -> f32 {
        strip - titlebar::strip_x(0.0, 0.0)
    }

    fn drag_pointer(app: &mut App, strip: f32) {
        let _ = app.update(Message::TabDragMove(iced::Point::new(
            strip_window_x(strip),
            20.0,
        )));
    }

    #[test]
    fn tabs_can_be_reordered_with_the_mouse() {
        let mut app = animated_app();
        app.w.window_width = 1400.0;
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        let layout = app.strip();
        let step = layout.tab_width + theme::dim::tab_gap();

        // Grab tab 0 and drag it over tab 2: the strip shows the drop, the tabs stay put.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(ids[0])));
        assert_eq!(app.w.active, 0);
        let grab = layout.slot_left(0) + 20.0;
        drag_pointer(&mut app, grab);
        drag_pointer(&mut app, grab + 0.6 * step);
        assert!(app.w.tab_drag.is_some_and(|drag| drag.is_active()));
        assert_eq!(tab_ids(&app), ids, "nothing moves before the release");
        let shown: Vec<usize> = app.tab_slots().iter().map(|(index, _)| *index).collect();
        assert_eq!(shown, vec![1, 0, 2], "the strip shows where it lands");
        assert!(
            app.w
                .anims
                .value(anim::Key::TabShift(ids[1]), Instant::now(), 0.0)
                > 0.0,
            "the tab that makes room slides"
        );
        let _ = app.view();
        drag_pointer(&mut app, grab + 2.0 * step);
        let _ = app.update(Message::TabDragEnd);
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(app.tab().id, ids[0]);
        assert!(app.w.tab_drag.is_none());

        // After the release, the pointer over other tabs has no effect any more.
        drag_pointer(&mut app, 0.0);
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(ids[1]))));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);

        // A click is no drag.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(ids[2])));
        drag_pointer(&mut app, layout.slot_left(1) + 5.0);
        drag_pointer(&mut app, layout.slot_left(1) + 6.0);
        let _ = app.update(Message::TabDragEnd);
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);
        assert_eq!(app.tab().id, ids[2]);
    }

    #[test]
    fn escape_or_losing_the_focus_cancels_a_tab_drag() {
        for how in 0..2 {
            let mut app = app();
            app.w.window_width = 1400.0;
            chord(&mut app, "T");
            let ids = tab_ids(&app);
            let layout = app.strip();
            let _ = app.update(Message::Title(titlebar::Event::SelectTab(ids[0])));
            drag_pointer(&mut app, 10.0);
            drag_pointer(&mut app, 10.0 + layout.slot_left(1));
            assert!(app.w.tab_drag.is_some_and(|drag| drag.is_active()));
            if how == 0 {
                named_key(&mut app, Named::Escape, Modifiers::empty());
            } else {
                let _ = app.update(Message::WindowFocus(false));
            }
            assert!(app.w.tab_drag.is_none(), "case {how}");
            let _ = app.update(Message::TabDragEnd);
            assert_eq!(tab_ids(&app), ids, "case {how}: nothing moved");
        }
    }

    #[test]
    fn a_tab_opened_during_a_drag_ends_it() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(ids[0])));
        assert!(app.w.tab_drag.is_some());
        chord(&mut app, "T");
        assert!(app.w.tab_drag.is_none());
    }

    fn tab_event(app: &mut App, event: titlebar::Event) {
        let _ = app.update(Message::Title(event));
    }

    fn tab_choice(app: &mut App, id: TabId, choice: tabmenu::Choice) {
        tab_event(app, titlebar::Event::TabMenu(id));
        assert_eq!(app.w.tab_menu.map(|menu| menu.tab), Some(id));
        let _ = app.update(Message::TabMenu(tabmenu::Message::Choose(id, choice)));
        assert!(app.w.tab_menu.is_none());
    }

    #[test]
    fn tabs_are_renamed_inline() {
        let mut app = app();
        chord(&mut app, "T");
        let id = app.w.tabs[0].id;
        let automatic = App::tab_label(&app.w.tabs[0], false);
        // Double click: the field opens with the title; unchanged it fixes nothing.
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        assert_eq!(
            app.w
                .tab_rename
                .as_ref()
                .map(|(tab, r)| (*tab, r.value.clone())),
            Some((id, automatic.clone()))
        );
        let _ = app.view();
        tab_event(&mut app, titlebar::Event::RenameCommit);
        assert!(app.w.tab_rename.is_none());
        assert_eq!(app.w.tabs[0].name, None);
        // Enter keeps the name (cleaned, without control characters).
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        tab_event(
            &mut app,
            titlebar::Event::RenameInput(" Logs\u{7}  ".into()),
        );
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert_eq!(app.w.tabs[0].name.as_deref(), Some("Logs"));
        assert_eq!(App::tab_label(&app.w.tabs[0], false), "Logs");
        // Escape keeps the old name.
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        tab_event(&mut app, titlebar::Event::RenameInput("other".into()));
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.tab_rename.is_none());
        assert_eq!(app.w.tabs[0].name.as_deref(), Some("Logs"));
        // A click elsewhere (the field lost the focus) keeps the text.
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::RenameTab)));
        assert_eq!(
            app.w.tab_rename.as_ref().map(|(tab, _)| *tab),
            Some(app.tab().id)
        );
        tab_event(&mut app, titlebar::Event::RenameInput("build".into()));
        let _ = app.update(Message::TabRenameFocus(None));
        assert_eq!(app.tab().name.as_deref(), Some("build"));
        // Empty: the automatic title again.
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        tab_event(&mut app, titlebar::Event::RenameInput("   ".into()));
        tab_event(&mut app, titlebar::Event::RenameCommit);
        assert_eq!(app.w.tabs[0].name, None);
        assert_eq!(App::tab_label(&app.w.tabs[0], false), automatic);
        // While the field is open, keys never reach the shell and pastes are dropped.
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        assert!(app.update(Message::Paste(Some("x".into()))).units() == 0);
    }

    #[test]
    fn the_tab_menu_colours_pins_and_protects() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(
            &mut app,
            ids[1],
            tabmenu::Choice::Color(Some(session_state::TabColor::Copper)),
        );
        assert_eq!(app.w.tabs[1].color, Some(session_state::TabColor::Copper));
        // Pinning moves the tab to the pinned ones at the left; the shown tab stays.
        let shown = app.tab().id;
        tab_choice(&mut app, ids[2], tabmenu::Choice::TogglePin);
        assert_eq!(tab_ids(&app), vec![ids[2], ids[0], ids[1]]);
        assert!(app.w.tabs[0].pinned);
        assert_eq!(app.tab().id, shown);
        tab_choice(&mut app, ids[1], tabmenu::Choice::TogglePin);
        assert_eq!(tab_ids(&app), vec![ids[2], ids[1], ids[0]]);
        assert_eq!(app.pinned_count(), 2);
        // The keyboard moves keep the areas apart.
        app.select_tab(1);
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::MoveTabRight)));
        assert_eq!(
            tab_ids(&app),
            vec![ids[2], ids[1], ids[0]],
            "not out of the pinned area"
        );
        // Unpinning: in front of the other tabs.
        tab_choice(&mut app, ids[2], tabmenu::Choice::TogglePin);
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2], ids[0]]);
        tab_choice(&mut app, ids[0], tabmenu::Choice::ToggleProtect);
        assert!(app.w.tabs[2].protected);
        // The strip and the menu build with all of it.
        tab_event(&mut app, titlebar::Event::TabMenu(ids[0]));
        let _ = app.view();
        // Keys: Down, Enter renames; any other key closes the menu.
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.tab_menu.is_none());
        assert_eq!(app.w.tab_rename.as_ref().map(|(tab, _)| *tab), Some(ids[0]));
        // The session keeps the options and brings them back.
        let snapshot = app.snapshot();
        let options: Vec<_> = snapshot
            .tabs
            .iter()
            .map(|tab| tab.options.clone())
            .collect();
        assert!(options[0].pinned && !options[1].pinned);
        assert_eq!(options[0].color, Some(session_state::TabColor::Copper));
        assert!(options[2].protected);
        let mut restored = app_without_tabs();
        restored.restore_tabs(
            &snapshot,
            GridSize {
                columns: 80,
                lines: 24,
            },
        );
        let back: Vec<_> = restored.w.tabs.iter().map(|tab| tab.options()).collect();
        assert_eq!(back, options);
    }

    /// An app whose tabs were all removed (to restore a snapshot into).
    fn app_without_tabs() -> App {
        let mut app = app();
        app.w.tabs.clear();
        app.w.active = 0;
        app
    }

    #[test]
    fn protected_tabs_ask_before_they_close() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        // Its close button: asked, Cancel (the focus) keeps it.
        tab_event(&mut app, titlebar::Event::CloseTab(ids[1]));
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Tab(_))
        ));
        let _ = app.view();
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.pending_close.is_none());
        assert_eq!(tab_ids(&app), ids);
        // Ctrl+Shift+W in its last pane, and the shortcut for the tab: asked too.
        app.select_tab(1);
        chord(&mut app, "W");
        assert!(app.w.pending_close.is_some());
        named_key(&mut app, Named::Escape, Modifiers::empty());
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::CloseTab)));
        assert!(app.w.pending_close.is_some());
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2]]);
        // The shortcut (Ctrl+F4) for an unprotected tab closes it at once.
        chord(&mut app, "T");
        let extra = app.tab().id;
        named_key(&mut app, Named::F4, Modifiers::CTRL);
        assert!(app.w.pending_close.is_none());
        assert!(app.tab_index(extra).is_none());
        // "Close others" with a protected one among them: one question for all.
        tab_choice(&mut app, ids[0], tabmenu::Choice::ToggleProtect);
        chord(&mut app, "T");
        let before = tab_ids(&app);
        tab_choice(&mut app, ids[2], tabmenu::Choice::CloseOthers);
        assert_eq!(
            app.w
                .pending_close
                .as_ref()
                .map(|pending| pending.why.clone()),
            Some(tabmenu::CloseWhy::Tabs { protected: 1 })
        );
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_eq!(tab_ids(&app), before);
        // Unprotected tabs to the right close at once.
        tab_choice(&mut app, ids[2], tabmenu::Choice::CloseRight);
        assert!(app.w.pending_close.is_none());
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2]]);
        // The window: asked while a protected tab is open.
        let _ = app.update(Message::CloseRequested);
        assert_eq!(
            app.w
                .pending_close
                .as_ref()
                .map(|pending| pending.why.clone()),
            Some(tabmenu::CloseWhy::Window { protected: 1 })
        );
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_eq!(tab_ids(&app), vec![ids[0], ids[2]]);
    }

    #[test]
    fn the_shell_ending_in_a_protected_tab_asks_and_keeping_starts_a_new_one() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let old = app.w.tabs[1]
            .panes
            .iter()
            .next()
            .map(|(_, pane)| pane.id)
            .unwrap();
        let _ = app.update(Message::Term(old, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(old, TermEvent::Exit(None)));
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Ended(_))
        ));
        assert_eq!(tab_ids(&app), ids, "the tab stays while asked");
        let _ = app.view();
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert_eq!(tab_ids(&app), ids);
        let new = app.w.tabs[1]
            .panes
            .iter()
            .next()
            .map(|(_, pane)| pane.id)
            .unwrap();
        assert_ne!(new, old, "a new shell runs in the tab");
        // Closing it after all.
        let _ = app.update(Message::Term(new, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert_eq!(tab_ids(&app), vec![ids[0]]);
    }

    #[test]
    fn a_restarted_shell_keeps_its_broadcast() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let only = |app: &App, index: usize| {
            app.w.tabs[index]
                .panes
                .iter()
                .next()
                .map(|(_, pane)| pane.id)
                .unwrap()
        };
        let (a, old) = (only(&app, 0), only(&app, 1));
        let ring = app.start_ring(&[a, old], false);
        let _ = app.toggle_input_line();
        assert!(app.w.tabs[1].input_line.is_some());
        // The shell ends; Cancel keeps the tab with a new shell, in the same broadcast.
        let end_and_keep = |app: &mut App, pane: PaneId| {
            let _ = app.update(Message::Term(pane, TermEvent::Exit(Some(0))));
            let _ = app.update(Message::Term(pane, TermEvent::Exit(None)));
            assert!(app.w.pending_close.is_some());
            let _ = app.view();
            named_key(app, Named::Escape, Modifiers::empty());
            assert!(app.w.pending_close.is_none());
        };
        end_and_keep(&mut app, old);
        let new = only(&app, 1);
        assert_ne!(new, old);
        let pane = app.pane_by_id(new).unwrap();
        assert_eq!(pane.ring.map(|ring| ring.id), Some(ring));
        assert!(!pane.broadcast_excluded);
        assert!(app.w.tabs[1].broadcasting());
        assert!(app.w.tabs[1].input_line.is_some(), "the input line stays");
        let targets = app.input_targets(Origin::InputLine(ids[1]));
        assert!(
            targets.contains(&new) && targets.contains(&a),
            "{targets:?}"
        );
        // An exclusion stays too.
        app.toggle_excluded(new);
        end_and_keep(&mut app, new);
        let newest = only(&app, 1);
        assert_ne!(newest, new);
        let pane = app.pane_by_id(newest).unwrap();
        assert_eq!(pane.ring.map(|ring| ring.id), Some(ring));
        assert!(pane.broadcast_excluded);
    }

    #[test]
    fn at_the_pane_limit_a_protected_tab_still_gets_its_new_shell() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let first_pane = |app: &App| {
            app.w.tabs[1]
                .panes
                .iter()
                .next()
                .map(|(_, pane)| pane.id)
                .unwrap()
        };
        let old = first_pane(&app);
        recovery_app::PANE_LIMIT.with(|limit| limit.set(Some(2)));
        let _ = app.update(Message::Term(old, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(old, TermEvent::Exit(None)));
        let _ = app.view();
        named_key(&mut app, Named::Escape, Modifiers::empty());
        recovery_app::PANE_LIMIT.with(|limit| limit.set(None));
        // The new shell takes the ended one's place: no extra slot needed.
        assert_ne!(first_pane(&app), old, "a new shell runs in the tab");
        assert_eq!(app.pane_count(), 2);
        assert!(
            !app.notices
                .iter()
                .any(|notice| notice.starts_with("There are already")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn a_tab_is_duplicated_beside_it() {
        let mut app = app();
        chord(&mut app, "E");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        app.w.tabs[0].name = Some("Work".into());
        app.w.tabs[0].color = Some(session_state::TabColor::Blue);
        tab_choice(&mut app, ids[0], tabmenu::Choice::Duplicate);
        assert_eq!(app.w.tabs.len(), 3);
        assert_eq!(app.w.tabs[0].id, ids[0]);
        assert_eq!(app.w.tabs[2].id, ids[1]);
        let copy = &app.w.tabs[1];
        assert_eq!(app.w.active, 1, "the copy is shown");
        assert_eq!(copy.panes.len(), 2, "the same split");
        assert_eq!(copy.name.as_deref(), Some("Work"));
        assert_eq!(copy.color, Some(session_state::TabColor::Blue));
        let _ = app.view();
    }

    #[test]
    fn closing_tabs_keeps_a_sensible_active_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);

        // Middle click or "×" on a tab before the active one: the active tab stays the same.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(ids[0])));
        assert_eq!(tab_ids(&app), vec![ids[1], ids[2]]);
        assert_eq!(app.tab().id, ids[2]);

        // The rightmost active tab closes: its left neighbour becomes active.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(ids[2])));
        assert_eq!(tab_ids(&app), vec![ids[1]]);
        assert_eq!(app.w.active, 0);

        // An unknown tab does not matter; the last tab stays until quitting.
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(999)));
        assert_eq!(app.w.tabs.len(), 1);
    }

    #[test]
    fn closing_the_last_pane_closes_the_tab() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "E");
        assert_eq!(app.tab().panes.len(), 2);
        // Ctrl+Shift+W: first the pane, then (last pane) the tab.
        chord(&mut app, "W");
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.tab().panes.len(), 1);
        chord(&mut app, "W");
        assert_eq!(app.w.tabs.len(), 1);
        assert_eq!(app.w.active, 0);
    }

    #[test]
    fn exit_in_an_inactive_tab_closes_its_pane_or_tab() {
        let mut app = app();
        let first_tab = app.tab().id;
        chord(&mut app, "E");
        let split_ids: Vec<PaneId> = app.w.tabs[0].panes.iter().map(|(_, p)| p.id).collect();
        chord(&mut app, "T");
        assert_eq!(app.w.active, 1);

        // A pane of the first (hidden) tab exits: only that pane disappears.
        let _ = app.update(Message::Term(split_ids[0], TermEvent::Exit(None)));
        assert_eq!(app.w.tabs[0].panes.len(), 1);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.tab().panes.len(), 1);

        // The last pane of the hidden tab exits: the tab disappears, the active one stays.
        let active_pane = app.focused().id;
        let _ = app.update(Message::Term(split_ids[1], TermEvent::Exit(None)));
        assert_eq!(app.w.tabs.len(), 1);
        assert_ne!(app.tab().id, first_tab);
        assert_eq!(app.focused().id, active_pane);
        assert_eq!(app.w.active, 0);
    }

    #[test]
    fn tab_title_follows_the_focused_pane_of_that_tab() {
        let mut app = app();
        let first_pane = app.focused().id;
        chord(&mut app, "T");
        let second_pane = app.focused().id;
        assert_eq!(App::tab_title(&app.w.tabs[1], false), None);
        assert_eq!(app.title(), APP_TITLE);

        // The title of a pane in a hidden tab reaches that tab, not the window title.
        set_title(&mut app, first_pane, "first");
        assert_eq!(App::tab_title(&app.w.tabs[0], false), Some("first"));
        assert_eq!(app.title(), APP_TITLE);
        set_title(&mut app, second_pane, "second\x1b[31m");
        assert_eq!(app.title(), "second[31m");

        // After a switch, the new tab's title applies to the window.
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.title(), "first");

        // In a split tab, the focused pane counts.
        chord(&mut app, "E");
        let inner = app.focused().id;
        assert_ne!(inner, first_pane);
        assert_eq!(app.title(), APP_TITLE);
        set_title(&mut app, inner, "inner");
        assert_eq!(app.title(), "inner");
        let _ = app.update(Message::Term(inner, TermEvent::ResetTitle));
        assert_eq!(App::tab_title(app.tab(), false), None);
    }

    #[test]
    fn view_events_reach_panes_of_inactive_tabs() {
        let mut app = app();
        let first_pane = app.focused().id;
        chord(&mut app, "T");
        let before = app.tab().id;
        let point = Point::new(Line(0), Column(0));
        let _ = app.update(Message::View(
            first_pane,
            ViewEvent::Select(Selecting::Start {
                kind: SelectionType::Simple,
                point,
                side: Side::Left,
            }),
        ));
        // A click from a hidden tab changes neither tab nor focus.
        assert_eq!(app.tab().id, before);
    }

    /// An app whose animations are allowed (setting on, system agrees), whatever the environment says.
    fn animated_app() -> App {
        let mut app = app();
        app.anim_env_off = false;
        app.settings.general.animations = true;
        app.system_animations = Some(true);
        app
    }

    #[test]
    fn opening_an_overlay_starts_a_fade_and_ticks_stop_afterwards() {
        let mut app = animated_app();
        let _ = app.update(Message::AnimTick);
        assert!(
            !app.w.anims.is_active(),
            "idle: no transition, no tick subscription"
        );
        app.w.picker = Some(picker::Picker::new());
        let _ = app.update(Message::AnimTick);
        assert!(app.w.anims.is_active());
        let now = Instant::now();
        assert!(
            app.w.anims.value(anim::Key::Picker, now, 1.0) < 1.0,
            "the picker starts translucent"
        );
        let _ = app.view();
        // The tick prunes finished transitions; afterwards nothing is subscribed.
        app.w.anims.prune(now + Duration::from_secs(1));
        assert!(!app.w.anims.is_active());
        assert_eq!(app.w.anims.value(anim::Key::Picker, now, 1.0), 1.0);
        // An overlay that stays open does not start again.
        let _ = app.update(Message::AnimTick);
        assert!(!app.w.anims.is_active());
    }

    #[test]
    fn nothing_animates_when_the_setting_the_system_or_the_environment_says_no() {
        for case in 0..3 {
            let mut app = animated_app();
            match case {
                0 => app.settings.general.animations = false,
                1 => app.system_animations = Some(false),
                _ => app.anim_env_off = true,
            }
            app.w.picker = Some(picker::Picker::new());
            app.w.menu = Some(menu::State::at(iced::Point::new(1.0, 1.0)));
            let _ = app.update(Message::AnimTick);
            assert!(!app.w.anims.is_active(), "case {case}");
            assert_eq!(
                app.w.anims.value(anim::Key::Picker, Instant::now(), 1.0),
                1.0
            );
            let _ = app.view();
        }
    }

    #[test]
    fn tab_hover_and_selection_fade() {
        let mut app = animated_app();
        let _ = app.update(Message::Title(titlebar::Event::NewTab));
        let _ = app.update(Message::AnimTick);
        let (old, new) = (app.w.tabs[0].id, app.w.tabs[1].id);
        let now = Instant::now();
        assert!(app.w.anims.is_active());
        assert!(
            app.w.anims.value(anim::Key::TabSelect(new), now, 1.0) < 1.0,
            "the new tab fades in"
        );
        assert!(
            app.w.anims.value(anim::Key::TabSelect(old), now, 0.0) > 0.0,
            "the old one fades out"
        );
        app.w.anims.prune(now + Duration::from_secs(1));
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(old))));
        assert!(
            app.w
                .anims
                .value(anim::Key::TabHover(old), Instant::now(), 1.0)
                < 1.0
        );
        let _ = app.view();
        app.w.anims.prune(Instant::now() + Duration::from_secs(1));
        assert!(!app.w.anims.is_active());
    }

    /// Switching to another app and back animates nothing: the window's focus and the pointer
    /// leaving end a tab's hover at once, and the hover that comes back with the pointer does
    /// not fade in either.
    #[test]
    fn a_change_of_the_window_focus_starts_no_animation() {
        let mut app = animated_app();
        let _ = app.update(Message::Title(titlebar::Event::NewTab));
        let id = app.w.tabs[0].id;
        app.w.anims.settle(|_| true);
        for focused in [false, true, false, true] {
            let _ = app.update(Message::WindowFocus(focused));
            assert!(!app.w.anims.is_active(), "focus {focused}");
        }
        // A hovered tab when the focus goes: the hover ends without a fade.
        app.w.anim_seen.hover_settles_until = None;
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(id))));
        assert!(
            app.w.anims.is_active(),
            "a hover inside the focused window fades"
        );
        let _ = app.update(Message::WindowFocus(false));
        assert!(!app.w.anims.is_active());
        assert_eq!(app.w.hovered_tab, None);
        // Back again: the pointer's enter right after the focus does not fade in.
        let _ = app.update(Message::WindowFocus(true));
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(id))));
        assert!(!app.w.anims.is_active());
        assert_eq!(app.w.hovered_tab, Some(id));
        // The pointer leaving the window (another app takes it) works the same.
        let _ = app.update(Message::PointerLeft);
        assert!(!app.w.anims.is_active());
        assert_eq!(app.w.hovered_tab, None);
        // Pointer moves over a window in the background change the hover at once.
        app.w.anim_seen.hover_settles_until = None;
        let _ = app.update(Message::WindowFocus(false));
        app.w.anim_seen.hover_settles_until = None;
        let _ = app.update(Message::Title(titlebar::Event::HoverTab(Some(id))));
        assert!(!app.w.anims.is_active());
        let _ = app.view();
    }

    #[test]
    fn every_overlay_builds_in_every_scheme() {
        // Also at other interface scales (the first is the default look).
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            let mut app = app();
            theme::dim::set_ui_scale(percent);
            let id = app.focused().id;
            app.w.menu = Some(menu::State {
                can_copy: true,
                broadcast: Some((id, false)),
                ..menu::State::at(iced::Point::new(10.0, 20.0))
            });
            app.w.pending_paste = Some(crate::modules::broadcast::ring::PendingPaste {
                source: id,
                text: "a\nb".into(),
                targets: vec![id, id + 1, id + 2],
                snippet: None,
                editor: false,
            });
            app.w.pending_run = Some(guard::PendingRun {
                origin: Origin::InputLine(app.tab().id),
                bytes: b"reboot\r".to_vec(),
                targets: vec![id],
                warning: guard::LiveWarning {
                    line: "reboot".into(),
                    rule: "reboot".into(),
                    hosts: vec!["db-live-1".into()],
                    uncertain: true,
                    plugin: None,
                    from_rule: None,
                    after_rule: None,
                },
            });
            app.w.host_dialog = Some(hostdialog::State::new(vec!["list".into()]));
            let mut picker = picker::Picker::new();
            picker.set_query("dns".into());
            app.w.picker = Some(picker);
            let mut palette = palette::State::new(
                palette_entries::build(&app.palette_snapshot()),
                &app.palette_mru,
                palette::visible_rows(Size::new(app.w.window_width, app.w.window_height)),
            );
            palette.set_query("new".into());
            app.w.palette = Some(palette);
            app.focused_mut().search = Some(search::SearchState::new(0));
            let _ = app.view();
            // The settings dialog on every page.
            for category in settings_ui::Category::ALL {
                let mut dialog =
                    settings_ui::State::with_hosts(settings_hosts::State::with_paths(None, None));
                dialog.category = category;
                app.settings_window = Some(app.w.key);
                app.settings_dialog = Some(dialog);
                let _ = app.view();
            }
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    /// An app whose pane runs a program that prints nothing, so the test alone decides what is on the screen.
    fn quiet_app() -> App {
        let shell = Shell::new("/bin/sleep".to_owned(), vec!["600".to_owned()]);
        App::with_shell(Some(shell)).0
    }

    fn feed_commands(app: &App, count: usize) {
        for n in 0..count {
            let text = blocks::tests::command_output(&format!("c{n}"), &format!("out{n}\r\n"), 0);
            blocks::tests::feed_session(&app.focused().session, &text);
        }
        blocks::tests::feed_session(&app.focused().session, "\x1b]133;A\x07$ \x1b]133;B\x07");
    }

    fn scrolled_back(app: &App) -> usize {
        app.focused().session.term.lock().grid().display_offset()
    }

    #[test]
    fn prompt_keys_jump_only_with_marks_and_leave_other_keys_alone() {
        let mut app = quiet_app();
        // Without marks the keys are no shortcuts: they would reach the program.
        for action in [Action::PrevPrompt, Action::NextPrompt] {
            assert!(!app.shortcut_applies(action));
        }
        let up = || {
            press(
                Key::Named(Named::ArrowUp),
                Modifiers::CTRL | Modifiers::SHIFT,
                None,
            )
        };
        let down = || {
            press(
                Key::Named(Named::ArrowDown),
                Modifiers::CTRL | Modifiers::SHIFT,
                None,
            )
        };
        let _ = app.update(up());
        assert_eq!(scrolled_back(&app), 0);

        feed_commands(&app, 40);
        for action in [Action::PrevPrompt, Action::NextPrompt] {
            assert!(app.shortcut_applies(action));
        }
        let _ = app.update(up());
        let first = scrolled_back(&app);
        assert!(first > 0, "scrolled to an earlier prompt");
        let _ = app.update(up());
        assert!(scrolled_back(&app) > first);
        let _ = app.update(down());
        assert_eq!(scrolled_back(&app), first);
        // The shortcuts are listed with the others and can be changed like them.
        assert_eq!(
            app.keymap.shortcut_label(Action::PrevPrompt),
            "Ctrl+Shift+Up"
        );
        assert_eq!(
            app.keymap.shortcut_label(Action::NextPrompt),
            "Ctrl+Shift+Down"
        );
        // A full-screen program keeps the keys.
        blocks::tests::feed_session(&app.focused().session, "\x1b[?1049h");
        assert!(!app.shortcut_applies(Action::PrevPrompt));
    }

    #[test]
    fn the_exit_marker_menu_copies_and_selects() {
        let mut app = quiet_app();
        let id = app.focused().id;
        feed_commands(&app, 3);
        let finished = app.focused().session.take_finished();
        assert_eq!(finished.len(), 3);
        let block = finished[0].block.id;
        let target = menu::BlockRef { pane: id, block };

        // A click on the marker opens a menu with the block's entries only.
        let position = iced::Point::new(5.0, 6.0);
        let _ = app.update(Message::View(id, ViewEvent::BlockMenu { block, position }));
        assert_eq!(
            app.w.menu,
            Some(menu::State {
                block: Some(target),
                block_only: true,
                rerun: app.focused().rerun_command(block).is_ok(),
                block_output: true,
                setup: menu::Setup {
                    no_snippets: true,
                    no_rules: true,
                    plugin_commands: false,
                    ai: false,
                    ai_levels: false,
                },
                ..menu::State::at(position)
            })
        );
        let _ = app.view();
        // A right click inside the block adds them to the usual menu.
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position,
                block: Some(block),
            },
        ));
        assert_eq!(
            app.w.menu.map(|m| (m.block, m.block_only)),
            Some((Some(target), false))
        );
        let _ = app.view();

        // Copying hands text to the clipboard; unknown blocks do nothing.
        for op in [menu::BlockOp::CopyCommand, menu::BlockOp::CopyOutput] {
            let task = app.update(Message::Menu(menu::Message::Block(op, target)));
            assert!(task.units() > 0, "{op:?}");
            assert!(app.w.menu.is_none(), "the menu closes");
        }
        let gone = menu::BlockRef {
            pane: id,
            block: 9999,
        };
        for op in [
            menu::BlockOp::CopyCommand,
            menu::BlockOp::CopyOutput,
            menu::BlockOp::SelectOutput,
        ] {
            assert_eq!(
                app.update(Message::Menu(menu::Message::Block(op, gone)))
                    .units(),
                0,
                "{op:?}"
            );
        }
        let gone = menu::BlockRef { pane: 4711, block };
        assert_eq!(
            app.update(Message::Menu(menu::Message::Block(
                menu::BlockOp::CopyOutput,
                gone
            )))
            .units(),
            0
        );

        // "Select output" selects exactly the output, so Ctrl+Shift+C copies it.
        assert!(app.focused().session.selection_text().is_none());
        let _ = app.update(Message::Menu(menu::Message::Block(
            menu::BlockOp::SelectOutput,
            target,
        )));
        assert_eq!(
            app.focused().session.selection_text().as_deref(),
            Some("out0")
        );
        // Menus of finished commands and the finished-command messages are harmless.
        let _ = app.update(Message::CommandFinished {
            pane: id,
            info: finished[0].clone(),
        });
    }

    #[test]
    fn context_menu_opens_focuses_and_dispatches() {
        let mut app = app();
        let first = app.tab().focus();
        let first_id = app.focused().id;
        chord(&mut app, "E");
        assert_ne!(app.tab().focus(), first);

        // A right click focuses the pane below it and opens the menu; without a selection, Copy is disabled.
        let position = iced::Point::new(10.0, 20.0);
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::ContextMenu {
                position,
                block: None,
            },
        ));
        assert_eq!(app.tab().focus(), first);
        assert_eq!(
            app.w.menu,
            Some(menu::State {
                recording: Some((first_id, false)),
                editor: Some((first_id, false)),
                scrollback: Some(menu::Scrollback {
                    pane: first_id,
                    viewer: app.view_env.viewer_name().is_some(),
                    line: None,
                }),
                reset: Some(first_id),
                watch: Some((first_id, false)),
                share: Some((first_id, false)),
                setup: menu::Setup {
                    no_snippets: true,
                    no_rules: true,
                    plugin_commands: false,
                    ai: false,
                    ai_levels: false,
                },
                // The clipboard module's entry and the core's "Customise the window".
                module_entries: 2,
                ..menu::State::at(position)
            })
        );

        // "Select all" closes the menu and selects; afterwards Copy is available.
        blocks::tests::feed_session(&app.focused().session, "text\r\n");
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SelectAll)));
        assert!(app.w.menu.is_none());
        assert!(app.focused().session.selection_text().is_some());
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::ContextMenu {
                position,
                block: None,
            },
        ));
        assert_eq!(app.w.menu.map(|m| m.can_copy), Some(true));

        // Escape only closes the menu; so does a click outside it.
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.menu.is_none());
        let _ = app.update(Message::View(
            first_id,
            ViewEvent::ContextMenu {
                position,
                block: None,
            },
        ));
        let _ = app.update(Message::Menu(menu::Message::Close));
        assert!(app.w.menu.is_none());

        // Splitting and closing use the same actions as the keyboard shortcuts.
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBelow)));
        assert_eq!(app.tab().panes.len(), 3);
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::ClosePane)));
        assert_eq!(app.tab().panes.len(), 2);
    }

    #[test]
    fn select_all_shortcut_marks_everything() {
        let mut app = app();
        type_text(&mut app, "echo all-here");
        enter(&mut app);
        assert!(wait_for(&app, "all-here"));
        chord(&mut app, "A");
        let text = app.focused().session.selection_text().expect("selection");
        assert!(text.contains("all-here"), "{text:?}");
    }

    fn ctrl(app: &mut App, character: &str, shift: bool) {
        let modifiers = if shift {
            Modifiers::CTRL | Modifiers::SHIFT
        } else {
            Modifiers::CTRL
        };
        let _ = app.update(press(Key::Character(character.into()), modifiers, None));
    }

    /// An app whose settings live in a fresh temporary config file.
    fn temp_dir(name: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(name)
    }

    #[test]
    fn zoom_is_saved_and_used_at_the_next_start() {
        let dir = temp_dir("zoom");
        let mut app = app_with_config(&dir);
        assert!(
            !dir.join("patina").exists(),
            "nothing is written before the first change"
        );
        ctrl(&mut app, "+", false);
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 16.0);
        let saved = config::load_from(&dir.join("patina").join("config.toml"));
        assert_eq!(saved.settings.appearance.font_size, 16.0);
        assert!(saved.notices.is_empty());
        let restarted = app_with_config(&dir);
        assert_eq!(restarted.metrics.font_size, 16.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zoom_backs_up_a_config_file_it_cannot_keep() {
        let dir = temp_dir("zoom-backup");
        let path = dir.join("patina").join("config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = "[terminal]\nscrollback_lines = 1_000\n[general]\ncheck_updates = false\n";
        std::fs::write(&path, original).unwrap();
        let mut app = app_with_config(&dir);
        assert!(
            app.settings.general.check_updates,
            "plain values are read from settings.toml only"
        );
        let _ = app.update(Message::NoticesDismiss);
        ctrl(&mut app, "+", false);
        let backup = dir.join("patina").join("config.toml.bak");
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        assert!(
            app.notices[0].contains("config.toml.bak"),
            "{:?}",
            app.notices
        );
        let saved = config::load_from(&path);
        assert!(saved.notices.is_empty(), "{:?}", saved.notices);
        assert_eq!(saved.settings.appearance.font_size, DEFAULT_FONT_SIZE + 1.0);
        assert!(saved.settings.general.check_updates);
        // Later saves leave the backup alone.
        ctrl(&mut app, "+", false);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Restores the global color scheme when a test ends.
    struct ResetScheme;
    impl Drop for ResetScheme {
        fn drop(&mut self) {
            colors::set_scheme(colors::Scheme::PatinaDark);
        }
    }

    fn ctrl_comma(app: &mut App) {
        let _ = app.update(press(Key::Character(",".into()), Modifiers::CTRL, None));
    }

    fn escape(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
    }

    #[test]
    fn a_drag_of_the_settings_dialog_ends_when_it_moves_to_another_window() {
        let mut app = app();
        app.open_settings();
        let _ = app.settings_message(settings_ui::Message::DragStart(settings_ui::Drag::Move));
        assert!(app.settings_dialog.as_ref().unwrap().dragging());
        // Opened again in the same window: the drag goes on.
        app.open_settings();
        assert!(app.settings_dialog.as_ref().unwrap().dragging());
        // Opened from another window: the dialog moves there without the drag.
        app.settings_window = Some(WinKey(app.w.key.0 + 1));
        app.open_settings();
        assert!(!app.settings_dialog.as_ref().unwrap().dragging());
    }

    #[test]
    fn settings_dialog_opens_and_closes() {
        let mut app = app();
        assert!(app.settings_dialog.is_none());
        // Shortcut: opens, the same shortcut closes.
        ctrl_comma(&mut app);
        assert!(app.settings_dialog.is_some());
        ctrl_comma(&mut app);
        assert!(app.settings_dialog.is_none());
        // Gear button in the title bar; Escape closes.
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        assert!(app.settings_dialog.is_some());
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
        // Context menu entry: closes the menu, opens the dialog.
        let id = app.focused().id;
        let position = iced::Point::new(10.0, 20.0);
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position,
                block: None,
            },
        ));
        assert!(app.w.menu.is_some());
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::OpenSettings)));
        assert!(app.w.menu.is_none());
        assert!(app.settings_dialog.is_some());
        // Only one dialog: opening again keeps the open one (and its page).
        let _ = app.update(Message::Settings(settings_ui::Message::Select(
            settings_ui::Category::Terminal,
        )));
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        assert_eq!(
            app.settings_dialog.as_ref().map(|d| d.category),
            Some(settings_ui::Category::Terminal)
        );
        // The ×, the backdrop and a text field's own Escape (captured) behave as specified.
        let _ = app.update(Message::Settings(settings_ui::Message::Close));
        assert!(app.settings_dialog.is_none());
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        let _ = app.update(Message::SearchKey(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
        assert!(
            app.settings_dialog.is_some(),
            "an Escape captured by a text field only leaves the field"
        );
    }

    #[test]
    fn settings_shortcut_works_with_a_changed_keymap() {
        let mut app = app();
        let overrides = [("settings.open".to_owned(), "ctrl+alt+p".to_owned())]
            .into_iter()
            .collect();
        let mut settings = app.settings.clone();
        settings.keys = overrides;
        let _ = app.update(Message::settings_changed(settings));
        ctrl_comma(&mut app);
        assert!(app.settings_dialog.is_none(), "the old chord is free now");
        let _ = app.update(press(
            Key::Character("p".into()),
            Modifiers::CTRL | Modifiers::ALT,
            None,
        ));
        assert!(app.settings_dialog.is_some());
        assert!(app.notices.is_empty());
        // An invalid override falls back to the default and tells the user.
        let mut settings = app.settings.clone();
        settings.keys = [("settings.open".to_owned(), "ctrl+q+z".to_owned())]
            .into_iter()
            .collect();
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.notices.len(), 1);
        let _ = app.update(Message::Settings(settings_ui::Message::Close));
        ctrl_comma(&mut app);
        assert!(app.settings_dialog.is_some());
    }

    #[test]
    fn keys_do_not_reach_the_shell_while_the_dialog_is_open() {
        let mut app = app();
        ctrl_comma(&mut app);
        type_text(&mut app, "echo hidden-$((6*7))");
        enter(&mut app);
        // Zoom still works and nothing else does (e.g. a new tab).
        ctrl(&mut app, "t", true);
        assert_eq!(app.w.tabs.len(), 1);
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 15.0);
        escape(&mut app);
        enter(&mut app);
        assert!(wait_for(&app, "$"), "{}", screen(&app));
        assert!(!has_output(&app, "hidden-42"), "{}", screen(&app));
        assert!(!has_output(&app, "echo hidden"), "{}", screen(&app));
    }

    #[test]
    fn host_dialog_opens_and_closes() {
        let mut app = app();
        assert!(app.w.host_dialog.is_none());
        // Shortcut: opens; Escape cancels.
        ctrl(&mut app, "l", true);
        assert!(app.w.host_dialog.is_some());
        escape(&mut app);
        assert!(app.w.host_dialog.is_none());
        // Context menu entry: closes the menu, opens the dialog.
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::OpenHostList)));
        assert!(app.w.menu.is_none());
        assert!(app.w.host_dialog.is_some());
        // An Escape captured by a text field cancels too; so does "Cancel".
        let _ = app.update(Message::SearchKey(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
        assert!(app.w.host_dialog.is_none());
        ctrl(&mut app, "l", true);
        let _ = app.update(Message::HostDialog(hostdialog::Msg::Cancel));
        assert!(app.w.host_dialog.is_none());
        // Ctrl+Enter with nothing to open (no hosts, then an invalid user) keeps it open.
        ctrl(&mut app, "l", true);
        let ctrl_enter = || press(Key::Named(Named::Enter), Modifiers::CTRL, None);
        let _ = app.update(ctrl_enter());
        assert!(app.w.host_dialog.is_some());
        let paste = iced::widget::text_editor::Edit::Paste(Arc::new("web01 web02".to_owned()));
        let _ = app.update(Message::HostDialog(hostdialog::Msg::Edit(
            iced::widget::text_editor::Action::Edit(paste),
        )));
        let _ = app.update(Message::HostDialog(hostdialog::Msg::UserMode(
            hostdialog::UserMode::Other,
        )));
        let _ = app.update(Message::HostDialog(hostdialog::Msg::User(
            "-oProxyCommand=x".to_owned(),
        )));
        let _ = app.update(ctrl_enter());
        let _ = app.update(Message::HostDialog(hostdialog::Msg::Open));
        assert!(app.w.host_dialog.is_some());
        assert_eq!(app.w.tabs.len(), 1);
        assert_eq!(app.tab().panes.len(), 1, "nothing was opened");
        // Opening the dialog again keeps its content.
        ctrl(&mut app, "l", true);
        assert_eq!(
            app.w
                .host_dialog
                .as_ref()
                .map(|d| d.form.parsed().valid.len()),
            Some(2)
        );
        let _ = app.view();
    }

    #[test]
    fn the_host_dialog_opens_each_host_with_its_login() {
        let mut app = app();
        launch_script(&mut app, "read line");
        ctrl(&mut app, "l", true);
        let paste = iced::widget::text_editor::Edit::Paste(Arc::new("root@a b".to_owned()));
        for message in [
            hostdialog::Msg::Edit(iced::widget::text_editor::Action::Edit(paste)),
            hostdialog::Msg::UserMode(hostdialog::UserMode::Other),
            hostdialog::Msg::User("deploy".to_owned()),
            hostdialog::Msg::Open,
        ] {
            let _ = app.update(Message::HostDialog(message));
        }
        assert!(app.w.host_dialog.is_none());
        let launches: Vec<connection::Launch> = app
            .w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter().filter_map(|(_, pane)| pane.launch.clone()))
            .collect();
        // The host's own user wins; the list user fills in for the other.
        let logins: Vec<(&str, Option<&str>)> = launches
            .iter()
            .map(|launch| (launch.host.as_str(), launch.user.as_deref()))
            .collect();
        assert_eq!(logins, [("a", Some("root")), ("b", Some("deploy"))]);
        assert_eq!(launches[0].command().unwrap().1, ["-l", "root", "--", "a"]);
    }

    #[test]
    fn the_host_dialog_keeps_its_text_under_a_close_question() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        ctrl(&mut app, "l", true);
        let edit = |app: &mut App, text: &str| {
            let paste = iced::widget::text_editor::Edit::Paste(Arc::new(text.to_owned()));
            let _ = app.update(Message::HostDialog(hostdialog::Msg::Edit(
                iced::widget::text_editor::Action::Edit(paste),
            )));
        };
        edit(&mut app, "web01 web02");
        let _ = app.update(Message::HostDialog(hostdialog::Msg::UserMode(
            hostdialog::UserMode::Other,
        )));
        let _ = app.update(Message::HostDialog(hostdialog::Msg::User(
            "deploy".to_owned(),
        )));
        let typed = |app: &App| {
            app.w
                .host_dialog
                .as_ref()
                .map(|dialog| (dialog.form.parsed().valid.len(), dialog.form.user.clone()))
        };
        let before = Some((2, "deploy".to_owned()));
        assert_eq!(typed(&app), before);
        let ring = |app: &App| {
            app.w
                .host_dialog
                .as_ref()
                .map(|dialog| dialog.focus.clone())
        };
        let ring_before = ring(&app);
        // The window is to close: the question comes over the dialog, which keeps its text.
        let _ = app.update(Message::CloseRequested);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Window { .. })
        ));
        assert_eq!(typed(&app), before);
        let _ = app.view();
        // The covered dialog takes nothing meanwhile; Escape answers the question only.
        edit(&mut app, " web03");
        escape(&mut app);
        assert!(app.w.pending_close.is_none());
        assert_eq!(typed(&app), before);
        // The focus goes back to where the dialog's ring is (`State::refocus`).
        assert_eq!(ring(&app), ring_before);
        // The shell of the protected tab ends: the question again; closing the tab keeps the
        // dialog, which belongs to no tab.
        let old = app.w.tabs[1]
            .panes
            .iter()
            .next()
            .map(|(_, pane)| pane.id)
            .unwrap();
        let _ = app.update(Message::Term(old, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(old, TermEvent::Exit(None)));
        assert!(matches!(
            app.w.pending_close.as_ref().map(|pending| &pending.why),
            Some(tabmenu::CloseWhy::Ended(_))
        ));
        assert_eq!(typed(&app), before);
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert_eq!(tab_ids(&app), vec![ids[0]]);
        assert_eq!(typed(&app), before);
        // Typing goes on in it afterwards.
        edit(&mut app, " web03");
        assert_eq!(typed(&app), Some((3, "deploy".to_owned())));
    }

    #[test]
    fn keys_do_not_reach_the_shell_while_the_host_dialog_is_open() {
        let mut app = app();
        ctrl(&mut app, "l", true);
        type_text(&mut app, "echo hidden-$((6*7))");
        enter(&mut app);
        // No shortcut works behind the dialog (e.g. a new tab), and pastes are dropped.
        ctrl(&mut app, "t", true);
        assert_eq!(app.w.tabs.len(), 1);
        let _ = app.update(Message::Paste(Some("echo pasted-$((6*7))\n".to_owned())));
        assert!(app.w.pending_paste.is_none());
        escape(&mut app);
        assert!(app.w.host_dialog.is_none());
        enter(&mut app);
        assert!(wait_for(&app, "$"), "{}", screen(&app));
        assert!(!has_output(&app, "hidden-42"), "{}", screen(&app));
        assert!(!has_output(&app, "pasted-42"), "{}", screen(&app));
        assert!(!screen(&app).contains("echo"), "{}", screen(&app));
    }

    #[test]
    fn host_picker_opens_closes_and_keeps_keys_from_the_shell() {
        let mut app = app();
        chord(&mut app, "h");
        let picker = app.w.picker.as_ref().expect("picker opens");
        assert!(picker.loading());
        let (load_id, search_id) = (picker.load_id, picker.search_id.clone());
        assert_eq!(app.search_focus_target(), Some(search_id));
        // Typing (with or without a focused field) and Enter never reach the shell.
        type_text(&mut app, "echo hidden-$((6*7))");
        enter(&mut app);
        let _ = app.update(Message::Paste(Some("echo pasted-$((5*5))\n".into())));
        for named in [
            Named::Tab,
            Named::ArrowDown,
            Named::ArrowUp,
            Named::PageDown,
            Named::Backspace,
            Named::Space,
        ] {
            named_key(&mut app, named, Modifiers::empty());
        }
        // Other shortcuts do nothing (no new tab); zoom still works.
        ctrl(&mut app, "t", true);
        assert_eq!(app.w.tabs.len(), 1);
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 15.0);
        // The hosts arrive from the background load; an invalid user blocks Enter.
        let host = hosts::Host {
            name: "web01".into(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        };
        let _ = app.update(Message::Picker(picker::Msg::Loaded(
            load_id,
            Ok((vec![host], vec!["Teleport: offline".into()])),
        )));
        let _ = app.update(Message::Picker(picker::Msg::Query(String::new())));
        let _ = app.update(Message::Picker(picker::Msg::User(
            "-oProxyCommand=x".into(),
        )));
        let picker = app.w.picker.as_ref().expect("still open");
        assert_eq!(picker.rows().len(), 1);
        assert_eq!(picker.errors, ["Teleport: offline"]);
        enter(&mut app);
        assert!(app.w.picker.is_some());
        assert_eq!(app.tab().panes.len(), 1);
        // The picker shortcut closes it again, Escape too (also when a field took it).
        chord(&mut app, "h");
        assert!(app.w.picker.is_none());
        chord(&mut app, "h");
        assert!(app.w.picker.is_some());
        let escape_event = keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        };
        let _ = app.update(Message::SearchKey(escape_event));
        assert!(app.w.picker.is_none());
        chord(&mut app, "h");
        let _ = app.update(Message::Picker(picker::Msg::Close));
        assert!(app.w.picker.is_none());
        // A late result for a closed picker is ignored.
        let _ = app.update(Message::Picker(picker::Msg::Loaded(
            load_id,
            Ok((Vec::new(), Vec::new())),
        )));
        assert!(app.w.picker.is_none());
        enter(&mut app);
        assert!(wait_for(&app, "$"), "{}", screen(&app));
        assert!(!has_output(&app, "hidden-42"), "{}", screen(&app));
        assert!(!has_output(&app, "pasted-25"), "{}", screen(&app));
        assert!(!has_output(&app, "echo hidden"), "{}", screen(&app));
    }

    fn palette_query(app: &mut App, query: &str) {
        let _ = app.update(Message::Palette(palette::Msg::Query(query.to_owned())));
    }

    fn escape_event() -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }
    }

    #[test]
    fn search_in_all_panes_opens_with_its_shortcut_and_keeps_keys_from_the_shell() {
        let mut app = app();
        chord(&mut app, "g");
        let state = app
            .w
            .all_search
            .as_ref()
            .expect("the card opens with Ctrl+Shift+G");
        assert_eq!(app.search_focus_target(), Some(state.input_id.clone()));
        type_text(&mut app, "echo hidden-$((6*7))");
        let _ = app.update(Message::Paste(Some("echo pasted-$((5*5))\n".into())));
        enter(&mut app);
        assert!(
            app.w.all_search.is_some(),
            "Enter without a match keeps it open"
        );
        ctrl(&mut app, "t", true);
        assert_eq!(app.w.tabs.len(), 1);
        // Alt+C toggles the case; the "c" the field enters meanwhile is no input.
        let _ = app.update(press(Key::Character("c".into()), Modifiers::ALT, None));
        assert!(app.w.all_search.as_ref().unwrap().case_sensitive);
        app.modifiers = Modifiers::ALT;
        let _ = app.update(Message::AllSearch(allsearch::Msg::Query("c".into())));
        app.modifiers = Modifiers::empty();
        assert_eq!(app.w.all_search.as_ref().unwrap().query, "");
        // The shortcut closes it again, so do Escape and a click beside it.
        chord(&mut app, "g");
        assert!(app.w.all_search.is_none());
        chord(&mut app, "g");
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.all_search.is_none());
        chord(&mut app, "g");
        let _ = app.update(Message::AllSearch(allsearch::Msg::Close));
        assert!(app.w.all_search.is_none());
        // The palette and the card do not stack.
        chord(&mut app, "g");
        let _ = app.open_palette(None);
        assert!(app.w.all_search.is_none() && app.w.palette.is_some());
        app.w.palette = None;
        // Late answers for a closed card do nothing.
        let _ = app.update(Message::AllSearchRun(1));
        let _ = app.update(Message::AllSearchDone(None));
        enter(&mut app);
        assert!(wait_for(&app, "$"), "{}", screen(&app));
        assert!(!has_output(&app, "hidden-42"), "{}", screen(&app));
        assert!(!has_output(&app, "pasted-25"), "{}", screen(&app));
    }

    #[test]
    fn command_palette_opens_with_its_shortcut_and_keeps_keys_from_the_shell() {
        let mut app = app();
        chord(&mut app, "p");
        let state = app
            .w
            .palette
            .as_ref()
            .expect("the palette opens with Ctrl+Shift+P");
        assert_eq!(app.search_focus_target(), Some(state.input_id.clone()));
        // Typing, Enter on an empty result, pastes and other shortcuts never reach the shell or act.
        palette_query(&mut app, "zzzzq");
        type_text(&mut app, "echo hidden-$((6*7))");
        let _ = app.update(Message::Paste(Some("echo pasted-$((5*5))\n".into())));
        enter(&mut app);
        assert!(
            app.w.palette.is_some(),
            "Enter without a match keeps it open"
        );
        ctrl(&mut app, "t", true);
        assert_eq!(app.w.tabs.len(), 1);
        // Zoom still works; the shortcut closes the palette again.
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 15.0);
        chord(&mut app, "p");
        assert!(app.w.palette.is_none());
        // Escape closes it, also when the search field took the key.
        chord(&mut app, "p");
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.palette.is_none());
        chord(&mut app, "p");
        let _ = app.update(Message::SearchKey(escape_event()));
        assert!(app.w.palette.is_none());
        // A click beside the card closes it; late messages for a closed palette do nothing.
        chord(&mut app, "p");
        let _ = app.update(Message::Palette(palette::Msg::Close));
        assert!(app.w.palette.is_none());
        palette_query(&mut app, "new");
        let _ = app.update(Message::Palette(palette::Msg::Click(0)));
        assert_eq!(app.w.tabs.len(), 1);
        enter(&mut app);
        assert!(wait_for(&app, "$"), "{}", screen(&app));
        assert!(!has_output(&app, "hidden-42"), "{}", screen(&app));
        assert!(!has_output(&app, "pasted-25"), "{}", screen(&app));
    }

    #[test]
    fn running_a_palette_entry_closes_it_first_and_dispatches() {
        let mut app = app();
        chord(&mut app, "p");
        palette_query(&mut app, "new tab");
        enter(&mut app);
        assert!(app.w.palette.is_none());
        assert_eq!(app.w.tabs.len(), 2);
        // A click runs the clicked row.
        chord(&mut app, "p");
        palette_query(&mut app, "split below");
        let panes = app.tab().panes.len();
        let _ = app.update(Message::Palette(palette::Msg::Click(0)));
        assert!(app.w.palette.is_none());
        assert_eq!(app.tab().panes.len(), panes + 1);
        // Keyboard navigation chooses the row: Down then Enter runs the second match.
        chord(&mut app, "p");
        palette_query(&mut app, "zoom");
        assert!(
            app.w
                .palette
                .as_ref()
                .is_some_and(|state| state.entry_at(1).is_some()),
            "two matches"
        );
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(app.w.palette.as_ref().map(|state| state.selected), Some(1));
        enter(&mut app);
        assert!(app.w.palette.is_none());
    }

    #[test]
    fn palette_entries_open_settings_pages_switch_tabs_and_open_host_lists() {
        let mut app = app();
        // A settings page: the palette is closed and the dialog is open on that page.
        chord(&mut app, "p");
        palette_query(&mut app, "settings: appearance");
        enter(&mut app);
        assert!(app.w.palette.is_none());
        assert_eq!(
            app.settings_dialog.as_ref().map(|dialog| dialog.category),
            Some(settings_ui::Category::Appearance)
        );
        app.settings_dialog = None;
        // A tab: found by its title, shown on Enter.
        let _ = app.update(Message::Title(titlebar::Event::NewTab));
        app.w.tabs[0].title = Some("alpha-tab".into());
        assert_eq!(app.w.active, 1);
        chord(&mut app, "p");
        palette_query(&mut app, "alpha-tab");
        enter(&mut app);
        assert_eq!(app.w.active, 0);
        // A host list opens the "Open hosts" dialog (nothing connects before "Open"); the
        // palette itself is closed. (Tests have no host list file: the empty dialog opens.)
        let tabs = app.w.tabs.len();
        let _ = app.run_palette_command(palette_entries::Command::OpenHostList("DNS live".into()));
        assert!(app.w.host_dialog.is_some());
        assert_eq!(app.w.tabs.len(), tabs);
        assert!(app.w.palette.is_none());
    }

    #[test]
    fn palette_remembers_recent_entries_and_shows_current_shortcuts() {
        let mut app = app();
        chord(&mut app, "p");
        assert!(app
            .w
            .palette
            .as_ref()
            .is_some_and(|state| state.rows().iter().all(|row| !row.recent)));
        palette_query(&mut app, "select all");
        enter(&mut app);
        chord(&mut app, "p");
        let state = app.w.palette.as_ref().expect("open again");
        let first = state.entry_at(0).expect("a first row");
        assert_eq!(
            first.command,
            palette_entries::Command::Action(Action::SelectAll)
        );
        assert!(state.rows()[0].recent);
        named_key(&mut app, Named::Escape, Modifiers::empty());
        // Rebound shortcuts show as the keymap has them; actions without a use are not offered.
        let chord_new = keymap::Chord::parse("ctrl+alt+n").unwrap();
        app.keymap.set(Action::NewTab, chord_new).unwrap();
        let entries = palette_entries::build(&app.palette_snapshot());
        let new_tab = entries
            .iter()
            .find(|entry| entry.command == palette_entries::Command::Action(Action::NewTab))
            .unwrap();
        assert_eq!(new_tab.shortcut.as_deref(), Some("Ctrl+Alt+N"));
        assert!(
            !entries
                .iter()
                .any(|entry| entry.command == palette_entries::Command::Action(Action::PrevPrompt)),
            "no marks: no prompt jump"
        );
        assert!(
            !entries
                .iter()
                .any(|entry| entry.command == palette_entries::Command::Action(Action::NextTab)),
            "one tab: nothing to switch to"
        );
        // The old chord opens a terminal tab no more, and the palette shortcut can be rebound too.
        app.keymap
            .set(
                Action::CommandPalette,
                keymap::Chord::parse("ctrl+alt+k").unwrap(),
            )
            .unwrap();
        chord(&mut app, "p");
        assert!(app.w.palette.is_none());
        let _ = app.update(press(
            Key::Character("k".into()),
            Modifiers::CTRL | Modifiers::ALT,
            None,
        ));
        assert!(app.w.palette.is_some());
    }

    #[test]
    fn connection_watch_skips_plain_shells() {
        let mut app = app();
        assert!(app.settings.hosts.history);
        let _ = app.update(Message::Housekeeping);
        assert!(app.focused().connection.is_none());
    }

    #[test]
    fn dialog_changes_go_through_settings_changed() {
        let dir = temp_dir("dialog");
        let mut app = app_with_config(&dir);
        ctrl_comma(&mut app);
        let set = |app: &mut App, change| {
            let _ = app.update(Message::Settings(settings_ui::Message::Set(change)));
        };
        let item = |app: &mut App, key: &'static str, value: patina_settings::Value| {
            let _ = app.update(Message::Settings(settings_ui::Message::Item(
                settings_app::items::Msg::Set(key, value),
            )));
        };
        use patina_settings::Value;
        item(&mut app, "general.check_updates", Value::Bool(false));
        item(&mut app, "general.restore_session", Value::Bool(false));
        item(&mut app, "terminal.cursor_blink", Value::Bool(true));
        item(&mut app, "terminal.copy_on_select", Value::Bool(true));
        item(
            &mut app,
            "terminal.cursor_shape",
            Value::Text("beam".into()),
        );
        set(
            &mut app,
            settings_ui::Change::FontFamily(Some("Hack".into())),
        );
        assert!(!app.settings.general.check_updates);
        assert!(!app.settings.general.restore_session);
        assert!(app.settings.terminal.cursor_blink && app.settings.terminal.copy_on_select);
        assert_eq!(
            app.settings.terminal.cursor_shape,
            config::CursorShapeSetting::Beam
        );
        assert_eq!(app.settings.appearance.font_family.as_deref(), Some("Hack"));
        // Saved, too.
        let saved = config::load_from(&dir.join("patina").join("config.toml")).settings;
        assert_eq!(saved, app.settings);
        // Language applies at once.
        item(&mut app, "general.language", Value::Text("de".into()));
        assert_eq!(i18n::language(), i18n::Lang::De);
        item(&mut app, "general.language", Value::Text("en".into()));
        assert_eq!(i18n::language(), i18n::Lang::En);
        // Typed numbers: invalid input is not applied, valid input is.
        let input = |app: &mut App, message| {
            let _ = app.update(Message::Settings(message));
        };
        input(
            &mut app,
            settings_ui::Message::Item(settings_app::items::Msg::Input(
                "terminal.scrollback_lines",
                "abc".into(),
            )),
        );
        assert_eq!(
            app.settings.terminal.scrollback_lines,
            config::DEFAULT_SCROLLBACK_LINES
        );
        input(
            &mut app,
            settings_ui::Message::Item(settings_app::items::Msg::Input(
                "terminal.scrollback_lines",
                "100001".into(),
            )),
        );
        assert_eq!(
            app.settings.terminal.scrollback_lines,
            config::DEFAULT_SCROLLBACK_LINES
        );
        input(
            &mut app,
            settings_ui::Message::Item(settings_app::items::Msg::Input(
                "terminal.scrollback_lines",
                "2500".into(),
            )),
        );
        assert_eq!(app.settings.terminal.scrollback_lines, 2500);
        input(
            &mut app,
            settings_ui::Message::Item(settings_app::items::Msg::Input(
                "appearance.font_size",
                "40".into(),
            )),
        );
        assert_eq!(app.settings.appearance.font_size, DEFAULT_FONT_SIZE);
        input(
            &mut app,
            settings_ui::Message::Item(settings_app::items::Msg::Input(
                "appearance.font_size",
                "18".into(),
            )),
        );
        assert_eq!(app.settings.appearance.font_size, 18.0);
        assert_eq!(app.metrics.font_size, 18.0);
        // Zoom with the keys while the dialog is open: the field shows the new value.
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 19.0);
        let dialog = app.settings_dialog.as_ref().expect("still open");
        // Only the font size field gives up its text; other typed numbers stay.
        assert!(!dialog.items.text.contains_key("appearance.font_size"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_page_changes_are_saved_and_typed_text_on_close() {
        let dir = temp_dir("dialog-hosts");
        let mut app = app_with_config(&dir);
        let path = dir.join("patina").join("config.toml");
        ctrl_comma(&mut app);
        let _ = app.update(Message::Settings(settings_ui::Message::Select(
            settings_ui::Category::Hosts,
        )));
        let _ = app.update(Message::Settings(settings_ui::Message::Set(
            settings_ui::Change::HostsTeleport(false),
        )));
        let _ = app.update(Message::Settings(settings_ui::Message::Set(
            settings_ui::Change::HostsLayout(config::GroupLayout::SingleTab),
        )));
        let mut want = config::Settings::default();
        want.hosts.teleport = false;
        want.hosts.layout = config::GroupLayout::SingleTab;
        assert_eq!(app.settings, want);
        assert_eq!(config::load_from(&path).settings, want);
        // Typed text waits for a pause; Escape closes the dialog and applies it.
        let _ = app.update(Message::Settings(settings_ui::Message::Hosts(
            settings_hosts::Msg::PatternInput("prod-*".into()),
        )));
        assert_eq!(app.settings.broadcast.live_pattern, "-live-");
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
        want.broadcast.live_pattern = "prod-*".into();
        assert_eq!(app.settings, want);
        assert_eq!(config::load_from(&path).settings, want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scheme_change_switches_the_palette() {
        let _reset = ResetScheme;
        let mut app = app();
        ctrl_comma(&mut app);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        let dark_background = colors::palette().background;
        let _ = app.update(Message::Settings(settings_ui::Message::Set(
            settings_ui::Change::Scheme(config::SchemeSetting::PatinaLight),
        )));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        assert_ne!(colors::palette().background, dark_background);
        assert_eq!(app.applied_scheme, Some(config::SchemeSetting::PatinaLight));
        let _ = app.update(Message::Settings(settings_ui::Message::Set(
            settings_ui::Change::Scheme(config::SchemeSetting::PatinaDark),
        )));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        assert_eq!(colors::palette().background, dark_background);
    }

    #[test]
    fn following_the_system_is_checked_again_in_the_background() {
        let _reset = ResetScheme;
        let mut app = app();
        ctrl_comma(&mut app);
        let change = |app: &mut App, value| {
            let _ = app.update(Message::Settings(settings_ui::Message::Set(
                settings_ui::Change::Scheme(value),
            )));
        };
        // A fixed scheme needs no timer and no question.
        change(&mut app, config::SchemeSetting::PatinaDark);
        assert!(!app.scheme_watch_wanted());
        let _ = app.update(Message::SchemeTick);
        assert!(!app.scheme_in_flight && app.scheme_asked.is_none());
        // Following the system: a tick asks once; while the question is out, no second one.
        change(&mut app, config::SchemeSetting::System);
        assert!(app.scheme_watch_wanted());
        let _ = app.update(Message::SchemeTick);
        assert!(app.scheme_in_flight);
        let asked = app.scheme_asked;
        assert!(asked.is_some());
        let _ = app.update(Message::SchemeTick);
        assert_eq!(app.scheme_asked, asked);
        // The answer is applied like a settings change; a missing answer changes nothing.
        colors::set_scheme(colors::Scheme::PatinaDark);
        let _ = app.update(Message::SchemeDetected(None));
        assert!(!app.scheme_in_flight);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaLight)));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaDark)));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        // An answer that arrives after the user chose a fixed scheme is ignored.
        change(&mut app, config::SchemeSetting::PatinaDark);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaLight)));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
    }

    #[test]
    fn a_change_the_portal_reports_leaves_the_question_out() {
        let _reset = ResetScheme;
        let mut app = app();
        ctrl_comma(&mut app);
        let _ = app.update(Message::Settings(settings_ui::Message::Set(
            settings_ui::Change::Scheme(config::SchemeSetting::System),
        )));
        assert!(app.scheme_in_flight, "choosing it asks");
        let asked = app.scheme_asked;
        colors::set_scheme(colors::Scheme::PatinaDark);
        let _ = app.update(Message::SchemeChanged(colors::Scheme::PatinaLight));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        assert_eq!(app.system_scheme, Some(colors::Scheme::PatinaLight));
        assert!(
            app.scheme_in_flight,
            "the answer to the question still comes"
        );
        // So no second question is started meanwhile.
        let _ = app.update(Message::SchemeTick);
        assert_eq!(app.scheme_asked, asked);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaLight)));
        assert!(!app.scheme_in_flight);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
    }

    #[test]
    fn choosing_follow_the_system_after_start_asks_in_the_background_and_shows_what_is_known() {
        let _reset = ResetScheme;
        let mut app = app();
        ctrl_comma(&mut app);
        let change = |app: &mut App, value| {
            let _ = app.update(Message::Settings(settings_ui::Message::Set(
                settings_ui::Change::Scheme(value),
            )));
        };
        change(&mut app, config::SchemeSetting::PatinaLight);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        // Nothing known about the desktop: the shown scheme stays until the answer arrives, and
        // the question is out (a background task, not a wait on the UI thread).
        change(&mut app, config::SchemeSetting::System);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        assert!(app.scheme_in_flight && !app.scheme_request);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaDark)));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        assert_eq!(app.system_scheme, Some(colors::Scheme::PatinaDark));
        // The desktop is known now: choosing it again shows it at once.
        change(&mut app, config::SchemeSetting::PatinaLight);
        change(&mut app, config::SchemeSetting::System);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
        // An answer that says nothing, with nothing known, means dark.
        app.system_scheme = None;
        colors::set_scheme(colors::Scheme::PatinaLight);
        let _ = app.update(Message::SchemeDetected(None));
        assert_eq!(colors::scheme(), colors::Scheme::PatinaDark);
    }

    #[test]
    fn a_profile_that_follows_the_system_follows_it_under_a_fixed_window_scheme() {
        let _reset = ResetScheme;
        let mut app = app();
        let mut system = profile("Sys");
        system.scheme = Some(config::SchemeSetting::System);
        app.settings
            .profiles
            .list
            .extend([system, profile("Plain")]);
        app.settings.appearance.scheme = config::SchemeSetting::PatinaDark;
        colors::set_scheme(colors::Scheme::PatinaDark);
        // No pane uses the profile yet: nothing to watch.
        assert!(!app.scheme_watch_wanted());
        app.new_tab_with(Some("Sys"));
        assert!(
            app.scheme_watch_wanted(),
            "an open pane with a profile that follows the desktop"
        );
        // The check without a portal asks; its answer moves the pane, not the window.
        let _ = app.update(Message::SchemeTick);
        assert!(app.scheme_in_flight);
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaLight)));
        assert_eq!(
            app.pane_scheme(app.focused()),
            Some(colors::Scheme::PatinaLight)
        );
        assert_eq!(
            colors::scheme(),
            colors::Scheme::PatinaDark,
            "the window keeps its fixed scheme"
        );
        // The desktop switches back later.
        let _ = app.update(Message::SchemeDetected(Some(colors::Scheme::PatinaDark)));
        assert_eq!(
            app.pane_scheme(app.focused()),
            Some(colors::Scheme::PatinaDark)
        );
        // Closing that pane (and tab) ends the watching.
        let tab = app.w.active;
        let _ = app.close_tab(tab);
        assert!(!app.scheme_watch_wanted());
    }

    #[test]
    fn the_subscription_ticks_for_the_scheme_while_a_profile_pane_follows_the_system() {
        let _reset = ResetScheme;
        let mut app = app();
        let mut system = profile("Sys");
        system.scheme = Some(config::SchemeSetting::System);
        app.settings.profiles.list.push(system);
        app.settings.appearance.scheme = config::SchemeSetting::PatinaLight;
        assert!(!app.scheme_watch_wanted());
        app.new_tab_with(Some("Sys"));
        assert!(app.scheme_watch_wanted());
        app.settings.appearance.scheme = config::SchemeSetting::System;
        assert!(app.scheme_watch_wanted());
    }

    #[test]
    fn housekeeping_timer_exists_only_with_a_chore() {
        let mut app = app();
        app.state_file = None;
        app.settings.hosts.history = true;
        assert!(app.housekeeping_wanted(), "host history");
        app.settings.hosts.history = false;
        assert!(
            !app.housekeeping_wanted(),
            "nothing to remember, nothing to record (a dead event loop reports itself)"
        );
        app.state_file = Some(PathBuf::from("/nonexistent/session.json"));
        assert!(app.housekeeping_wanted(), "remembered layout");
        app.settings.general.restore_session = false;
        assert!(!app.housekeeping_wanted());
        // Old recordings are cleaned up once a day: the tick looks whether it is due.
        app.settings.recording.keep_days = 7;
        assert!(app.housekeeping_wanted(), "recordings to clean up");
    }

    #[test]
    fn output_within_a_frame_waits_for_the_frame_tick() {
        let mut app = app();
        let id = app.focused().id;
        assert!(!app.frame_pace.wants_ticks(Instant::now()), "no output yet");
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        // The picture counts as just rebuilt for the next output, however long this update took
        // on a loaded machine (two wake-ups more than a frame apart both draw at once).
        let _ = app
            .frame_pace
            .output(id, Instant::now() + Duration::from_secs(60));
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert!(
            app.frame_pace.wants_ticks(Instant::now()),
            "ticks while output comes"
        );
        let _ = app.update(Message::FrameTick);
        assert!(
            app.frame_pace.take_due(Instant::now()).is_empty(),
            "the tick redrew the due pane"
        );
    }

    #[test]
    fn a_pane_whose_event_loop_died_is_ended_with_a_notice() {
        let mut app = app();
        app.split_focused(Axis::Vertical);
        assert_eq!(app.tab().panes.len(), 2);
        let id = app.focused().id;
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert_eq!(app.tab().panes.len(), 2, "a healthy loop changes nothing");
        assert!(app.notices.is_empty());
        let handle = app.tab().focus();
        app.w.tabs[0]
            .panes
            .get_mut(handle)
            .unwrap()
            .session
            .simulate_dead_loop();
        // The loop's end wakes the window.
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert!(app.pane_by_id(id).is_none(), "the frozen pane is closed");
        assert_eq!(app.tab().panes.len(), 1);
        assert_eq!(app.notices.len(), 1);
        // Reported once only.
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert_eq!(app.notices.len(), 1);
    }

    #[test]
    fn a_host_pane_whose_event_loop_died_stays_as_ended() {
        let mut app = app_with_host();
        let id = app.focused().id;
        let handle = app.tab().focus();
        app.w.tabs[0]
            .panes
            .get_mut(handle)
            .unwrap()
            .session
            .simulate_dead_loop();
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert!(
            matches!(status_of(&app, id), connection::Status::Ended { .. }),
            "{:?}",
            status_of(&app, id)
        );
        assert_eq!(app.notices.len(), 1);
    }

    #[test]
    fn search_timer_exists_only_while_output_waits() {
        let mut app = app();
        assert!(!app.search_pending());
        chord(&mut app, "F");
        let id = app.focused().id;
        let _ = app.update(Message::Search(
            id,
            SearchMsg::Input("zzz-no-such-text".into()),
        ));
        assert!(!app.search_pending(), "an open search alone needs no timer");
        // Output right after a scan waits for the pause. The scan of the input took as long as
        // the machine let it (its cost lengthens the pause): one that took no time ends now.
        let search = app.focused_mut().search.as_mut().unwrap();
        search.hold_scans_until(Instant::now());
        let due = search.output(Instant::now());
        assert!(!due);
        assert!(app.search_pending());
        std::thread::sleep(crate::search::MIN_GAP + Duration::from_millis(50));
        let _ = app.update(Message::SearchTick);
        assert!(!app.search_pending());
    }

    #[test]
    fn search_pacing_takes_no_terminal_lock_while_no_scan_is_due() {
        let mut app = app();
        chord(&mut app, "F");
        let id = app.focused().id;
        let _ = app.update(Message::Search(id, SearchMsg::Input("needle-xyz".into())));
        app.focused_mut()
            .search
            .as_mut()
            .unwrap()
            .hold_scans_until(Instant::now() + Duration::from_secs(60));
        // Another thread holds the terminal, like the PTY thread during a long read.
        let term = Arc::clone(&app.focused().session.term);
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = term.lock();
            locked_tx.send(()).unwrap();
            // Released when the test is done, or after a while, so that a lock taken by
            // mistake fails the test instead of hanging it.
            let _ = done_rx.recv_timeout(Duration::from_secs(3));
        });
        locked_rx.recv().unwrap();
        let started = Instant::now();
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        let _ = app.update(Message::SearchTick);
        let waited = started.elapsed();
        let _ = done_tx.send(());
        holder.join().unwrap();
        assert!(
            waited < Duration::from_secs(2),
            "waited {waited:?} for the terminal"
        );
        assert!(app.search_pending(), "noted for a later scan");
    }

    #[test]
    fn output_in_a_hidden_tab_is_drawn_and_searched_when_its_tab_comes_back() {
        let mut app = app();
        chord(&mut app, "F");
        let hidden = app.focused().id;
        let first_tab = app.w.tabs[0].id;
        let _ = app.update(Message::Search(
            hidden,
            SearchMsg::Input("needle-xyz".into()),
        ));
        assert_eq!(
            app.focused().search.as_ref().unwrap().counter(),
            "No matches"
        );
        // Another tab comes to the front (the search bar stays in the first one).
        chord(&mut app, "T");
        assert_eq!(app.w.active, 1);
        // Output arrives in the hidden pane.
        blocks::tests::feed_session(
            &app.w.tabs[0].panes.iter().next().unwrap().1.session,
            "a needle-xyz here\r\nand needle-xyz again\r\n",
        );
        let _ = app.update(Message::Term(hidden, TermEvent::Wakeup));
        let search = app.w.tabs[0]
            .panes
            .iter()
            .next()
            .unwrap()
            .1
            .search
            .as_ref()
            .unwrap();
        assert!(
            search.pending(),
            "noted, not scanned while the tab is hidden"
        );
        assert_eq!(search.counter(), "No matches");
        assert!(!app.search_pending(), "no timer for a tab nobody looks at");
        let _ = app.update(Message::SearchTick);
        assert_eq!(
            app.w.tabs[0]
                .panes
                .iter()
                .next()
                .unwrap()
                .1
                .search
                .as_ref()
                .unwrap()
                .counter(),
            "No matches"
        );
        // Back in the first tab the results are current at once.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(first_tab)));
        let search = app.w.tabs[0]
            .panes
            .iter()
            .next()
            .unwrap()
            .1
            .search
            .as_ref()
            .unwrap();
        assert!(!search.pending());
        assert!(search.counter().ends_with("/2"), "{}", search.counter());
    }

    #[test]
    fn scheme_from_the_config_is_applied_at_startup() {
        let _reset = ResetScheme;
        let dir = temp_dir("startscheme");
        let path = dir.join("patina").join("config.toml");
        let mut settings = config::Settings::default();
        settings.appearance.scheme = config::SchemeSetting::PatinaLight;
        config::save_to(&path, &settings).unwrap();
        let app = app_with_config(&dir);
        assert_eq!(colors::scheme(), colors::Scheme::PatinaLight);
        assert_eq!(
            app.settings.appearance.scheme,
            config::SchemeSetting::PatinaLight
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keymap_comes_from_the_config_at_startup() {
        let dir = temp_dir("startkeys");
        let path = dir.join("patina").join("config.toml");
        let mut settings = config::Settings::default();
        settings
            .keys
            .insert("settings.open".into(), "ctrl+alt+p".into());
        config::save_to(&path, &settings).unwrap();
        let mut app = app_with_config(&dir);
        assert_eq!(
            app.keymap.shortcut_label(keymap::Action::OpenSettings),
            "Ctrl+Alt+P"
        );
        let _ = app.update(press(
            Key::Character("p".into()),
            Modifiers::CTRL | Modifiers::ALT,
            None,
        ));
        assert!(app.settings_dialog.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_checking_follows_the_setting() {
        // The subscription is only added while the setting is on (see `subscription`).
        let mut app = app();
        assert!(app.settings.general.check_updates);
        let mut settings = app.settings.clone();
        settings.general.check_updates = false;
        let _ = app.update(Message::settings_changed(settings));
        assert!(!app.settings.general.check_updates);
    }

    #[test]
    fn settings_changed_stores_saves_and_applies() {
        let dir = temp_dir("changed");
        let mut app = app_with_config(&dir);
        let mut settings = app.settings.clone();
        settings.appearance.font_size = 20.0;
        settings.general.language = config::LanguageSetting::German;
        settings.terminal.scrollback_lines = 7;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.metrics.font_size, 20.0);
        assert_eq!(i18n::language(), i18n::Lang::De);
        let saved = config::load_from(&dir.join("patina").join("config.toml")).settings;
        assert_eq!(saved, app.settings);
        assert_eq!(saved.terminal.scrollback_lines, 7);
        // Out-of-range input is limited.
        let mut settings = app.settings.clone();
        settings.appearance.font_size = 1000.0;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.settings.appearance.font_size, MAX_FONT_SIZE);
        // Back to English for the other tests.
        let mut settings = app.settings.clone();
        settings.general.language = config::LanguageSetting::English;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(i18n::language(), i18n::Lang::En);
        assert!(app.notices.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_errors_become_notices() {
        let dir = temp_dir("saveerror");
        // A file where the config directory should be.
        std::fs::write(dir.join("patina"), "x").unwrap();
        let mut app = app_with_config(&dir);
        ctrl(&mut app, "+", false);
        assert_eq!(app.metrics.font_size, 15.0, "the zoom still works");
        // One from loading (the path is unusable), one each for host-info.toml, modules.toml and
        // bars.toml beside it, one from saving.
        assert_eq!(app.notices.len(), 5);
        let _ = app.update(Message::NoticesDismiss);
        assert!(app.notices.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn outside_changes_are_reloaded_but_not_our_own() {
        let dir = temp_dir("reload");
        let path = dir.join("patina").join("settings.toml");
        let mut app = app_with_config(&dir);
        ctrl(&mut app, "+", false);
        let stamp = app.config_file.stamp;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.config_file.stamp, stamp);
        assert!(app.notices.is_empty());

        // Edited from outside: applied at once.
        std::fs::write(
            &path,
            "[appearance]\nfont_size = 22\n[general]\ncheck_updates = false\n[terminal]\nscrollback_lines = 123\n",
        )
        .unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.metrics.font_size, 22.0);
        assert!(!app.settings.general.check_updates);
        // Terminal options reach the running sessions too.
        assert_eq!(app.fx.options.scrollback_lines, 123);
        assert!(app.notices.is_empty());

        // A typo keeps the running value and says so.
        std::fs::write(&path, "[appearance]\nfont_size = \"big\"\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.metrics.font_size, 22.0);
        assert_eq!(app.notices.len(), 1);

        // Complete garbage: nothing changes, one notice.
        std::fs::write(&path, "[[[\n???\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.metrics.font_size, 22.0);
        assert_eq!(app.notices.len(), 1);

        // Deleted: running settings stay.
        std::fs::remove_file(&path).unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.metrics.font_size, 22.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reload_with_problems_never_deletes_the_broadcast_history_file() {
        let dir = temp_dir("historyreload");
        let path = dir.join("patina").join("settings.toml");
        let history = dir
            .join("state")
            .join(crate::modules::broadcast::history::FILE_NAME);
        let mut app = app_with_config(&dir);
        app.broadcast_history =
            crate::modules::broadcast::history::History::open(Some(history.clone()), false, true).0;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "[broadcast]\nhistory_file = true\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(app.settings.broadcast.history_file);
        let _ = app.toggle_input_line();
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("uptime".into()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(history.exists());
        // A broken section header: the key is lost, the setting falls back to "off", and the
        // file the user chose to keep stays (it is no longer written).
        std::fs::write(
            &path,
            "[broadcst]\nhistory_file = true\n[appearance]\nfont_size = 15\n",
        )
        .unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(!app.settings.broadcast.history_file);
        assert!(!app.notices.is_empty());
        assert!(history.exists(), "the history file is kept");
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("w".into()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(!std::fs::read_to_string(&history).unwrap().contains("\"w\""));
        // Fixed: written again; switched off on purpose: deleted.
        std::fs::write(&path, "[broadcast]\nhistory_file = true\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(std::fs::read_to_string(&history).unwrap().contains("\"w\""));
        std::fs::write(&path, "[broadcast]\nhistory_file = false\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert!(!history.exists());
    }

    /// A save never overwrites a hand edit that the poll has not seen yet: the file is loaded instead and
    /// the user is asked to repeat the change.
    #[test]
    fn a_save_does_not_overwrite_an_unseen_hand_edit() {
        let dir = temp_dir("save-edit");
        let path = dir.join("patina").join("settings.toml");
        let mut app = app_with_config(&dir);
        ctrl(&mut app, "+", false);
        let zoomed = app.settings.appearance.font_size;
        assert!(path.exists());
        // An edit by hand, before the next poll; then a change in the program.
        std::fs::write(
            &path,
            "[general]\ncheck_updates = false\n[terminal]\nscrollback_lines = 321\n",
        )
        .unwrap();
        ctrl(&mut app, "+", false);
        assert_eq!(
            app.settings.appearance.font_size, 14.0,
            "the edit is applied, not the change (its file has no font size)"
        );
        assert_eq!(zoomed, 15.0);
        assert!(
            !app.settings.general.check_updates && app.settings.terminal.scrollback_lines == 321,
            "the edit is in use"
        );
        assert!(std::fs::read_to_string(&path)
            .unwrap()
            .contains("scrollback_lines = 321"));
        assert!(
            app.notices.iter().any(|notice| notice.contains("reloaded")),
            "{:?}",
            app.notices
        );
        // The user repeats the change: it is saved now, with the edit kept.
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, 15.0);
        let saved = config::load_from(&path).settings;
        assert_eq!(saved.appearance.font_size, 15.0);
        assert_eq!(saved.terminal.scrollback_lines, 321);
        // A deleted settings file counts as a change of the files: the next change reloads once
        // (the running values stay), the one after writes the file again.
        std::fs::remove_file(&path).unwrap();
        ctrl(&mut app, "+", false);
        ctrl(&mut app, "+", false);
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same for snippets.toml: a hand edit the poll has not seen yet is loaded, not overwritten.
    #[test]
    fn a_snippet_save_does_not_overwrite_an_unseen_hand_edit() {
        let dir = temp_dir("save-snippet-edit");
        let folder = dir.join("patina");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("snippets.toml");
        std::fs::write(&file, TWO_SNIPPETS).unwrap();
        let mut app = app_with_config(&dir);
        assert_eq!(app.settings.snippets.list.len(), 2);
        let with_new = |app: &App| {
            let mut changed = app.settings.clone();
            changed.snippets.list.push(snippets::Snippet {
                name: "New".into(),
                description: "d".into(),
                text: "ls".into(),
                enter: false,
                scope: Default::default(),
            });
            changed
        };
        // An edit by hand (a third snippet, all valid), then a change in the settings before the poll.
        std::fs::write(
            &file,
            format!("{TWO_SNIPPETS}\n[[snippet]]\nname = \"By hand\"\ntext = \"uptime\"\n"),
        )
        .unwrap();
        let _ = app.update(Message::settings_changed(with_new(&app)));
        let names = |app: &App| -> Vec<String> {
            app.settings
                .snippets
                .list
                .iter()
                .map(|snippet| snippet.name.clone())
                .collect()
        };
        assert_eq!(
            names(&app),
            ["Disk", "Say", "By hand"],
            "the edit is in use"
        );
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("By hand") && !text.contains("\"New\""),
            "{text}"
        );
        assert!(
            app.notices.iter().any(|notice| notice.contains("reloaded")),
            "{:?}",
            app.notices
        );
        // The user repeats the change: it is saved now, with the edit kept.
        let _ = app.update(Message::settings_changed(with_new(&app)));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("By hand") && text.contains("\"New\""),
            "{text}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A reload of the config file replaces the notices of the config file only: a theme, snippet or
    /// save problem that is still on the bar stays.
    #[test]
    fn a_config_reload_keeps_the_notices_of_other_sources() {
        let dir = temp_dir("reload-notices");
        let path = dir.join("patina").join("settings.toml");
        let mut app = app_with_config(&dir);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        app.add_notice("Color scheme file x.toml: broken.".to_owned());
        std::fs::write(&path, "[appearance]\nfont_size = \"big\"\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.notices.len(), 2, "{:?}", app.notices);
        // Another bad value: the old config notice is replaced, not added to.
        std::fs::write(&path, "[general]\ncheck_updates = \"maybe\"\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.notices.len(), 2, "{:?}", app.notices);
        assert!(app.notices.iter().any(|notice| notice.contains("x.toml")));
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.contains("check_updates")));
        // The config is fine now: only its own notice goes away.
        std::fs::write(&path, "[general]\ncheck_updates = false\n").unwrap();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.notices, ["Color scheme file x.toml: broken."]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_scale_follows_the_setting_and_not_the_terminal_zoom() {
        let mut app = app();
        assert_eq!(theme::dim::ui_scale(), 1.0);
        assert_eq!(
            scaled_size(MIN_SIZE),
            MIN_SIZE,
            "the default look is unchanged"
        );
        let before = app.tab_view_state();

        let mut settings = app.settings.clone();
        settings.appearance.ui_scale = 150;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(theme::dim::ui_scale(), 1.5);
        assert_eq!(scaled_size(MIN_SIZE), Size::new(960.0, 540.0));
        assert_ne!(
            app.tab_view_state(),
            before,
            "the tab strip is laid out again"
        );
        assert_eq!(panename::strip_height(), 1.5 * (22.0 + 6.0));

        // The terminal zoom changes the terminal font only.
        let metrics = app.metrics;
        ctrl(&mut app, "+", false);
        assert!(app.metrics.width > metrics.width);
        assert_eq!(theme::dim::ui_scale(), 1.5);
        assert_eq!(panename::strip_height(), 1.5 * (22.0 + 6.0));

        // A value from outside the range is limited.
        let mut settings = app.settings.clone();
        settings.appearance.ui_scale = 5000;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(app.settings.appearance.ui_scale, theme::dim::UI_SCALE_MAX);
        assert_eq!(theme::dim::ui_scale(), 2.0);

        // A new window starts from its own settings again.
        let fresh = App::build(None, None, config::LoadReport::default(), None, false).0;
        assert_eq!(fresh.settings.appearance.ui_scale, 100);
        assert_eq!(theme::dim::ui_scale(), 1.0);
    }

    #[test]
    fn zoom_changes_font_size_within_limits() {
        let mut app = app();
        let start = app.metrics;
        assert_eq!(start.font_size, DEFAULT_FONT_SIZE);

        // "+" (own key), "=" and Shift+"=" increase; "-" decreases.
        ctrl(&mut app, "+", false);
        assert_eq!(app.metrics.font_size, 15.0);
        assert!(app.metrics.width > start.width && app.metrics.height > start.height);
        ctrl(&mut app, "=", false);
        ctrl(&mut app, "+", true);
        assert_eq!(app.metrics.font_size, 17.0);
        ctrl(&mut app, "-", false);
        assert_eq!(app.metrics.font_size, 16.0);

        // Ctrl+0 restores the default.
        ctrl(&mut app, "0", false);
        assert_eq!(app.metrics.font_size, DEFAULT_FONT_SIZE);

        // Limits 8 and 32.
        for _ in 0..40 {
            ctrl(&mut app, "-", false);
        }
        assert_eq!(app.metrics.font_size, MIN_FONT_SIZE);
        for _ in 0..40 {
            ctrl(&mut app, "+", false);
        }
        assert_eq!(app.metrics.font_size, MAX_FONT_SIZE);
    }

    #[test]
    fn zoom_resizes_the_grid_and_the_shell() {
        let mut app = app();
        // Area as reported by the window; the grid follows the cell size.
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        let before = app.focused().session.window_size();
        for _ in 0..3 {
            ctrl(&mut app, "+", false);
        }
        let after = app.focused().session.window_size();
        assert!(after.num_cols < before.num_cols && after.num_lines < before.num_lines);
        assert_eq!(
            usize::from(after.num_cols),
            grid_size(Size::new(800.0, 400.0), app.metrics).columns
        );

        // The shell learns the new size.
        type_text(&mut app, "stty size");
        enter(&mut app);
        let expected = format!("{} {}", after.num_lines, after.num_cols);
        assert!(wait_for(&app, &expected), "{}", screen(&app));
    }

    #[test]
    fn zoom_reaches_panes_of_all_tabs() {
        let mut app = app();
        let first = app.focused().id;
        let _ = app.update(Message::View(
            first,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        chord(&mut app, "T");
        let second = app.focused().id;
        let _ = app.update(Message::View(
            second,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        chord(&mut app, "E");
        assert_eq!(app.w.tabs.len(), 2);
        // Back to the first tab; the second is now hidden and no longer reports anything.
        let _ = app.update(press(Key::Named(Named::PageUp), Modifiers::CTRL, None));
        assert_eq!(app.w.active, 0);

        for _ in 0..4 {
            ctrl(&mut app, "+", false);
        }
        let expected = grid_size(Size::new(800.0, 400.0), app.metrics);
        let hidden = &app.w.tabs[1];
        for (_, pane) in hidden.panes.iter() {
            let size = pane.session.window_size();
            assert_eq!(f32::from(size.cell_width), app.metrics.width.trunc());
            assert_eq!(usize::from(size.cell_height), app.metrics.height as usize);
            if pane.id == second {
                assert_eq!(
                    (usize::from(size.num_cols), usize::from(size.num_lines)),
                    (expected.columns, expected.lines)
                );
            }
        }
        let visible = app.focused().session.window_size();
        assert_eq!(usize::from(visible.num_cols), expected.columns);
    }

    fn key_event(
        key: Key,
        modified_key: Key,
        code: Code,
        location: Location,
        modifiers: Modifiers,
        text: Option<&str>,
    ) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key,
            modified_key,
            physical_key: Physical::Code(code),
            location,
            modifiers,
            text: text.map(Into::into),
            repeat: false,
        }
    }

    fn keypad_event(code: Code, digit: &str) -> Message {
        // NumLock on: the key reports its digit; the physical key says it is on the keypad.
        Message::Key(key_event(
            Key::Unidentified,
            Key::Character(digit.into()),
            code,
            Location::Numpad,
            Modifiers::empty(),
            Some(digit),
        ))
    }

    #[test]
    fn keypad_keys_follow_the_keypad_mode_of_the_program() {
        use alacritty_terminal::term::TermMode;
        let wait_mode = |app: &App, on: bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if app.focused().session.mode().contains(TermMode::APP_KEYPAD) == on {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        // `cat -v` shows what arrives, without the terminal's own echo.
        let mut app = app();
        type_text(&mut app, "stty -echo; printf '\\033>'; cat -v");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!app.focused().session.mode().contains(TermMode::APP_KEYPAD));
        let _ = app.update(keypad_event(Code::Numpad5, "5"));
        enter(&mut app);
        assert!(
            wait_for(&app, "5"),
            "numeric keypad: the digit\n{}",
            screen(&app)
        );

        // The program switches to the application keypad (DECKPAM). The interrupt flushes
        // what was typed before the shell is back, so `ctrl_c` waits for its prompt.
        ctrl_c(&mut app);
        type_text(&mut app, "printf '\\033='; cat -v");
        enter(&mut app);
        assert!(wait_mode(&app, true), "{}", screen(&app));
        let _ = app.update(keypad_event(Code::Numpad5, "5"));
        let _ = app.update(keypad_event(Code::Numpad8, "8"));
        enter(&mut app);
        assert!(
            wait_for(&app, "^[Ou^[Ox"),
            "application keypad: ESC O u, ESC O x\n{}",
            screen(&app)
        );
        // Keys of the main block are not keypad keys.
        type_text(&mut app, "5");
        enter(&mut app);
        assert!(wait_for(&app, "5"), "{}", screen(&app));
    }

    #[test]
    fn numpad_and_non_latin_ctrl_keys_reach_the_shell() {
        let mut app = app();
        type_text(&mut app, "echo kp");
        // NumLock on: KP1 / KP5 have End / no key as base key.
        for (base, digit, code) in [
            (Key::Named(Named::End), "1", Code::Numpad1),
            (Key::Unidentified, "5", Code::Numpad5),
        ] {
            let event = key_event(
                base,
                Key::Character(digit.into()),
                code,
                Location::Numpad,
                Modifiers::empty(),
                Some(digit),
            );
            let _ = app.update(Message::Key(event));
        }
        enter(&mut app);
        assert!(wait_for(&app, "kp15"), "{}", screen(&app));

        // Ctrl+С on a Cyrillic layout interrupts like Ctrl+C.
        type_text(&mut app, "sleep 30");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        let es = || Key::Character("с".into());
        let _ = app.update(Message::Key(key_event(
            es(),
            es(),
            Code::KeyC,
            Location::Standard,
            Modifiers::CTRL,
            Some("с"),
        )));
        type_text(&mut app, "echo after-es");
        enter(&mut app);
        assert!(wait_for(&app, "after-es"), "{}", screen(&app));
    }

    #[test]
    fn input_fields_keep_pastes_and_keys_away_from_the_shell() {
        let mut app = app();
        chord(&mut app, "F");
        // Context menu paste and middle click bypass the shortcut handling.
        let _ = app.update(Message::Paste(Some("echo pasted-search\n".to_owned())));
        // A key after the field lost the focus (a click on its buttons) puts the focus back.
        let task = app.update(press(
            Key::Character("x".into()),
            Modifiers::empty(),
            Some("x"),
        ));
        assert!(task.units() > 0, "the key refocuses the search field");
        assert!(app.focused().search.is_some());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());

        chord(&mut app, "R");
        let _ = app.update(Message::Paste(Some("echo pasted-rename\n".to_owned())));
        rename_msg(&mut app, RenameMsg::Cancel);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!screen(&app).contains("pasted-"), "{}", screen(&app));

        // With the fields closed a paste reaches the shell again.
        let _ = app.update(Message::Paste(Some("echo pasted-after\n".to_owned())));
        assert!(wait_for(&app, "pasted-after"), "{}", screen(&app));
    }

    #[test]
    fn select_all_works_while_the_search_field_has_the_focus() {
        let mut app = app();
        type_text(&mut app, "echo marker-sel");
        enter(&mut app);
        assert!(wait_for(&app, "marker-sel"));
        chord(&mut app, "F");
        // The focused input field captures Ctrl+Shift+A; it arrives as SearchKey.
        let event = key_event(
            Key::Character("a".into()),
            Key::Character("A".into()),
            Code::KeyA,
            Location::Standard,
            Modifiers::CTRL | Modifiers::SHIFT,
            Some("\u{1}"),
        );
        let _ = app.update(Message::SearchKey(event));
        let selected = app.focused().session.selection_text().unwrap_or_default();
        assert!(selected.contains("marker-sel"), "{selected:?}");
        assert!(app.focused().search.is_some());
    }

    #[test]
    fn search_bar_captures_keys_and_restores_the_view() {
        let mut app = app();
        type_text(&mut app, "seq 1 80; echo finished");
        enter(&mut app);
        assert!(wait_for(&app, "finished"));

        chord(&mut app, "F");
        assert!(app.focused().search.is_some());

        // Input does not go to the shell, not even arrow keys or Enter.
        let _ = app.update(press(Key::Named(Named::ArrowUp), Modifiers::empty(), None));
        let _ = app.update(press(
            Key::Character("x".into()),
            Modifiers::empty(),
            Some("x"),
        ));
        let id = app.focused().id;
        let _ = app.update(Message::Search(id, SearchMsg::Input("7".into())));
        {
            let search = app.focused().search.as_ref().unwrap();
            // 7, 17, 27 ... 77 as well as 70-79 among the printed numbers.
            assert!(search.matches.len() > 10, "{}", search.matches.len());
        }
        std::thread::sleep(Duration::from_millis(200));
        assert!(!screen(&app).contains("xx"), "{}", screen(&app));

        // Enter / Shift+Enter step through the matches.
        let first = app.focused().search.as_ref().unwrap().current;
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::empty(), None));
        let second = app.focused().search.as_ref().unwrap().current;
        assert_ne!(first, second);
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::SHIFT, None));
        assert_eq!(app.focused().search.as_ref().unwrap().current, first);

        // Alt+C toggles case sensitivity.
        assert!(!app.focused().search.as_ref().unwrap().case_sensitive);
        let _ = app.update(press(Key::Character("c".into()), Modifiers::ALT, None));
        assert!(app.focused().search.as_ref().unwrap().case_sensitive);

        // Escape closes the bar and restores the position.
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
        assert_eq!(app.focused().session.term.lock().grid().display_offset(), 0);

        // Afterwards input reaches the shell again.
        type_text(&mut app, "echo back-again");
        enter(&mut app);
        assert!(wait_for(&app, "back-again"), "{}", screen(&app));
    }

    #[test]
    fn search_is_recomputed_when_zoom_reflows_the_grid() {
        let mut app = app();
        type_text(&mut app, "seq 1 80; echo finished");
        enter(&mut app);
        assert!(wait_for(&app, "finished"));
        chord(&mut app, "F");
        let id = app.focused().id;
        let _ = app.update(Message::Search(id, SearchMsg::Input("finished".into())));
        let fresh =
            |app: &App| search::find_all(&app.focused().session.term.lock(), "finished", false).0;
        let before = app.focused().search.as_ref().unwrap().matches.clone();
        assert_eq!(before, fresh(&app));

        // Bigger cells: fewer rows and columns, the lines get new numbers.
        ctrl(&mut app, "+", false);
        let search = app.focused().search.as_ref().unwrap();
        assert_ne!(
            search.matches, before,
            "the zoom should have moved the lines"
        );
        assert_eq!(search.matches, fresh(&app));
        assert!(search.current.is_some_and(|i| i < search.matches.len()));
    }

    #[test]
    fn search_works_together_with_menu_and_tab_shortcuts() {
        let mut app = app();
        chord(&mut app, "F");
        let id = app.focused().id;
        assert!(app.focused().search.is_some());

        // Escape closes the context menu first; only the second one closes the search bar.
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 10.0),
                block: None,
            },
        ));
        assert!(app.w.menu.is_some());
        let _ = app.update(Message::SearchKey(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            modified_key: Key::Named(Named::Escape),
            physical_key: iced::keyboard::key::Physical::Unidentified(
                iced::keyboard::key::NativeCode::Unidentified,
            ),
            location: iced::keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
        assert!(app.w.menu.is_none());
        assert!(app.focused().search.is_some());

        // Tab shortcuts work despite an open search; the new tab has no search bar.
        chord(&mut app, "T");
        assert_eq!(app.w.tabs.len(), 2);
        assert!(app.focused().search.is_none());
        let _ = app.update(press(Key::Named(Named::PageUp), Modifiers::CTRL, None));
        assert!(app.focused().search.is_some());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
    }

    /// Ctrl+Shift+<letter> exactly as winit 0.30 (xkb) delivers it on Wayland:
    /// the unshifted base key, the shifted key, the physical key and, as text,
    /// the control character the letter gives with Ctrl.
    fn ctrl_shift_letter(letter: char, code: Code) -> Message {
        let control = char::from(letter as u8 - b'a' + 1).to_string();
        Message::Key(key_event(
            Key::Character(letter.to_string().into()),
            Key::Character(letter.to_ascii_uppercase().to_string().into()),
            code,
            Location::Standard,
            Modifiers::CTRL | Modifiers::SHIFT,
            Some(&control),
        ))
    }

    #[test]
    fn ctrl_shift_shortcuts_work_with_the_keys_wayland_delivers() {
        let mut app = app();
        let _ = app.update(ctrl_shift_letter('f', Code::KeyF));
        assert!(
            app.focused().search.is_some(),
            "Ctrl+Shift+F opens the search bar"
        );
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
        // Cyrillic layout: the F key gives "а"; the physical key decides.
        let cyrillic = || Key::Character("а".into());
        let event = key_event(
            cyrillic(),
            cyrillic(),
            Code::KeyF,
            Location::Standard,
            Modifiers::CTRL | Modifiers::SHIFT,
            Some("\u{6}"),
        );
        let _ = app.update(Message::Key(event));
        assert!(
            app.focused().search.is_some(),
            "Ctrl+Shift+F on a Cyrillic layout"
        );
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));

        // The other letter shortcuts arrive the same way.
        let _ = app.update(ctrl_shift_letter('t', Code::KeyT));
        assert_eq!(app.w.tabs.len(), 2);
        let _ = app.update(ctrl_shift_letter('e', Code::KeyE));
        assert_eq!(app.tab().panes.len(), 2);
        let _ = app.update(ctrl_shift_letter('w', Code::KeyW));
        assert_eq!(app.tab().panes.len(), 1);
        let _ = app.update(ctrl_shift_letter('r', Code::KeyR));
        assert!(app.focused().rename.is_some());
    }

    #[test]
    fn search_opens_from_the_context_menu_and_the_header_bar() {
        let mut app = app();
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::Search)));
        assert!(app.focused().search.is_some());
        assert!(app.w.menu.is_none());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());

        let task = app.update(Message::Title(titlebar::Event::OpenSearch));
        assert!(app.focused().search.is_some());
        assert!(task.units() > 0, "the search field gets the focus");
        // A second click only puts the focus back; the bar stays open.
        let _ = app.update(Message::Title(titlebar::Event::OpenSearch));
        assert!(app.focused().search.is_some());
    }

    /// bash with readline's default (emacs) key bindings, independent of the user's inputrc.
    fn bash_app() -> App {
        let args = [
            "INPUTRC=/dev/null",
            "PS1=$ ",
            "bash",
            "--norc",
            "--noprofile",
        ];
        let shell = Shell::new("/usr/bin/env".to_owned(), args.map(str::to_owned).to_vec());
        App::with_shell(Some(shell)).0
    }

    fn ctrl_named(app: &mut App, named: Named, text: Option<&str>) -> Task<Message> {
        app.update(press(Key::Named(named), Modifiers::CTRL, text))
    }

    #[test]
    fn word_editing_shortcuts_reach_the_shell() {
        let mut app = bash_app();
        // Before readline runs, the tty itself would take DEL as erase.
        let end = Instant::now() + Duration::from_secs(5);
        while !screen(&app).starts_with('$') && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        type_text(&mut app, "echo aa bb cc");
        // Ctrl+Backspace deletes "cc" (xkb gives the text BS with Ctrl+Backspace).
        let _ = ctrl_named(&mut app, Named::Backspace, Some("\u{8}"));
        type_text(&mut app, "dd");
        // Two words back (before "bb"), Ctrl+Delete deletes "bb".
        let _ = ctrl_named(&mut app, Named::ArrowLeft, None);
        let _ = ctrl_named(&mut app, Named::ArrowLeft, None);
        let _ = ctrl_named(&mut app, Named::Delete, None);
        // One word forward: behind "dd".
        let _ = ctrl_named(&mut app, Named::ArrowRight, None);
        type_text(&mut app, "ee");
        enter(&mut app);
        assert!(wait_for(&app, "aa ddee"), "{}", screen(&app));
    }

    #[test]
    fn word_editing_shortcuts_stay_out_of_input_fields_and_full_screen_programs() {
        let mut app = app();
        // With the search bar open nothing reaches the shell; the key refocuses the field.
        chord(&mut app, "F");
        let task = ctrl_named(&mut app, Named::ArrowLeft, None);
        assert!(task.units() > 0);
        assert!(app.focused().search.is_some());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));

        // In the alternate screen (vim, less) the keys keep their xterm encoding.
        assert!(app.shortcut_applies(Action::WordLeft));
        type_text(&mut app, "printf '\\033[?1049h'; sleep 30");
        enter(&mut app);
        let alt_screen = |app: &App| {
            app.focused()
                .session
                .mode()
                .contains(alacritty_terminal::term::TermMode::ALT_SCREEN)
        };
        let end = Instant::now() + Duration::from_secs(5);
        while !alt_screen(&app) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(alt_screen(&app), "{}", screen(&app));
        for action in [
            Action::DeleteWordLeft,
            Action::DeleteWordRight,
            Action::WordLeft,
            Action::WordRight,
        ] {
            assert!(!app.shortcut_applies(action), "{action:?}");
        }
        assert!(app.shortcut_applies(Action::Search));
    }

    fn rename_msg(app: &mut App, msg: RenameMsg) {
        let id = app.focused().id;
        let _ = app.update(Message::Rename(id, msg));
    }

    fn rename_with(app: &mut App, text: &str) {
        chord(app, "R");
        rename_msg(app, RenameMsg::Input(text.to_owned()));
        enter(app);
    }

    #[test]
    fn rename_flow_opens_commits_cancels_and_clears() {
        let mut app = app();
        assert!(app.focused().rename.is_none() && app.focused().name.is_none());

        chord(&mut app, "R");
        assert!(app.focused().rename.is_some());
        // Keystrokes go to the input field, not to the shell.
        let id = app.focused().id;
        rename_msg(&mut app, RenameMsg::Input("build".into()));
        assert_eq!(app.focused().rename.as_ref().unwrap().value, "build");
        // Enter commits.
        enter(&mut app);
        assert!(app.focused().rename.is_none());
        assert_eq!(app.focused().name.as_deref(), Some("build"));

        // Escape discards the edit; the old name stays. The input starts with the old name.
        chord(&mut app, "R");
        assert_eq!(app.focused().rename.as_ref().unwrap().value, "build");
        rename_msg(&mut app, RenameMsg::Input("other".into()));
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().rename.is_none());
        assert_eq!(app.focused().name.as_deref(), Some("build"));

        // Captured keys (the input field handled them) arrive as SearchKey and still apply.
        chord(&mut app, "R");
        rename_msg(&mut app, RenameMsg::Input("other".into()));
        let _ = app.update(Message::SearchKey(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        }));
        assert_eq!(app.focused().name.as_deref(), Some("other"));

        // An empty text clears the name.
        rename_with(&mut app, "  ");
        assert_eq!(app.focused().name, None);
        assert_eq!(app.focused().id, id);

        // Menu entry opens the input as well.
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::RenamePane)));
        assert!(app.focused().rename.is_some());
        rename_msg(&mut app, RenameMsg::Cancel);
        assert!(app.focused().rename.is_none());
    }

    #[test]
    fn rename_keystrokes_do_not_reach_the_shell() {
        let mut app = app();
        chord(&mut app, "R");
        type_text(&mut app, "echo leaked");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!screen(&app).contains("leaked"), "{}", screen(&app));
        // Tab shortcuts still work while the input is open.
        chord(&mut app, "R");
        chord(&mut app, "T");
        assert_eq!(app.w.tabs.len(), 2);
        // The input of the pane that lost the focus is applied.
        assert!(app.w.tabs[0]
            .panes
            .iter()
            .all(|(_, pane)| pane.rename.is_none()));
    }

    #[test]
    fn names_are_sanitized_trimmed_and_limited() {
        let mut app = app();
        rename_with(&mut app, "  my\n\x1b[31m pane \t ");
        assert_eq!(app.focused().name.as_deref(), Some("my[31m pane"));
        rename_with(&mut app, &"z".repeat(500));
        assert_eq!(
            app.focused().name.as_ref().unwrap().chars().count(),
            panename::MAX_NAME_CHARS
        );
        // The field itself already bounds what is typed.
        chord(&mut app, "R");
        rename_msg(&mut app, RenameMsg::Input("q".repeat(500)));
        assert_eq!(
            app.focused().rename.as_ref().unwrap().value.chars().count(),
            panename::MAX_NAME_CHARS
        );
    }

    #[test]
    fn name_replaces_the_shell_title_in_tab_and_window_title() {
        let mut app = app();
        let id = app.focused().id;
        set_title(&mut app, id, "shell title");
        assert_eq!(app.title(), "shell title");
        rename_with(&mut app, "api server");
        assert_eq!(app.title(), "api server");
        assert_eq!(App::tab_title(app.tab(), false), Some("api server"));
        // New shell titles do not override the name.
        set_title(&mut app, id, "newer");
        assert_eq!(app.title(), "api server");
        // Clearing the name brings the shell title back.
        rename_with(&mut app, "");
        assert_eq!(app.title(), "newer");
    }

    #[test]
    fn click_on_the_terminal_applies_the_name() {
        let mut app = app();
        let id = app.focused().id;
        chord(&mut app, "R");
        rename_msg(&mut app, RenameMsg::Input("clicked".into()));
        let start = Selecting::Start {
            kind: SelectionType::Simple,
            point: Point::new(Line(0), Column(0)),
            side: Side::Left,
        };
        let _ = app.update(Message::View(id, ViewEvent::Select(start)));
        assert!(app.focused().rename.is_none());
        assert_eq!(app.focused().name.as_deref(), Some("clicked"));
    }

    #[test]
    fn switching_tabs_applies_an_open_rename() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "R");
        rename_msg(&mut app, RenameMsg::Input("left behind".into()));
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.w.active, 0);
        assert!(app.w.tabs[1]
            .panes
            .iter()
            .all(|(_, pane)| pane.rename.is_none()));
        assert_eq!(App::tab_title(&app.w.tabs[1], false), Some("left behind"));
    }

    #[test]
    fn label_strip_shrinks_the_grid_and_tells_the_shell() {
        let mut app = app();
        let id = app.focused().id;
        let area = Size::new(800.0, 400.0);
        let _ = app.update(Message::View(id, ViewEvent::Resized(area)));
        let before = app.focused().session.window_size();
        assert_eq!(
            usize::from(before.num_lines),
            grid_size(area, app.metrics).lines
        );

        // The strip appears with the input field.
        chord(&mut app, "R");
        let shrunk = Size::new(area.width, area.height - panename::strip_height());
        let opened = app.focused().session.window_size();
        assert_eq!(
            usize::from(opened.num_lines),
            grid_size(shrunk, app.metrics).lines
        );
        assert!(opened.num_lines < before.num_lines);

        // Cancelling without a name removes it again.
        rename_msg(&mut app, RenameMsg::Cancel);
        assert_eq!(
            app.focused().session.window_size().num_lines,
            before.num_lines
        );

        // With a name the strip stays; the shell sees the smaller size.
        rename_with(&mut app, "named");
        assert_eq!(
            app.focused().session.window_size().num_lines,
            opened.num_lines
        );
        type_text(&mut app, "stty size");
        enter(&mut app);
        let expected = format!("{} {}", opened.num_lines, opened.num_cols);
        assert!(wait_for(&app, &expected), "{}", screen(&app));

        // Clearing the name gives the lines back.
        rename_with(&mut app, "");
        assert_eq!(
            app.focused().session.window_size().num_lines,
            before.num_lines
        );
        assert_eq!(app.focused().area, area);
    }

    fn sh() -> Option<Shell> {
        Some(crate::test_env::shell())
    }

    #[test]
    fn broadcast_pill_takes_a_header_row_and_gives_it_back() {
        let mut app = app();
        let id = app.focused().id;
        let area = Size::new(800.0, 400.0);
        let _ = app.update(Message::View(id, ViewEvent::Resized(area)));
        let before = usize::from(app.focused().session.window_size().num_lines);
        assert!(!app.focused().has_strip(false));
        assert!(app.focused().has_strip(true));

        app.set_broadcast(0, true);
        let shrunk = Size::new(area.width, area.height - panename::strip_height());
        let on = usize::from(app.focused().session.window_size().num_lines);
        assert_eq!(on, grid_size(shrunk, app.metrics).lines);
        assert!(on < before);

        app.set_broadcast(0, false);
        assert_eq!(
            usize::from(app.focused().session.window_size().num_lines),
            before
        );
    }

    #[test]
    fn header_row_height_adds_up() {
        assert_eq!(
            panename::strip_height(),
            theme::dim::pane_strip_row() + theme::dim::pane_strip_gap()
        );
    }

    fn state_dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(tag)
    }

    fn waits_for_cwd(app: &App, tab: usize, handle: PaneId, expected: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let cwd = app.w.tabs[tab]
                .panes
                .get(handle)
                .and_then(|p| p.session.working_directory());
            if cwd == Some(expected.into()) {
                return true;
            }
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn restore_rebuilds_tabs_layout_ratios_and_directories() {
        use session_state::testing::{Layout, SplitAxis};
        use session_state::{Snapshot, TabSnap};
        let dir = state_dir("restore");
        let file = dir.join("patina").join("session.json");
        let pane = |cwd: &str| Layout::Pane {
            cwd: Some(cwd.to_owned()),
            name: None,
            launch: None,
            excluded: false,
            profile: None,
            agent: None,
            plugin_view: None,
        };
        let nested = Layout::Split {
            axis: SplitAxis::Vertical,
            ratio: 0.3,
            a: Box::new(pane("/usr")),
            b: Box::new(Layout::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.7,
                a: Box::new(pane("/tmp")),
                b: Box::new(pane("/definitely/not/here")),
            }),
        };
        let snapshot = Snapshot {
            windows: Vec::new(),
            version: session_state::VERSION,
            active: 1,
            tabs: vec![
                TabSnap {
                    options: session_state::TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(nested.clone(), 1),
                },
                TabSnap {
                    options: session_state::TabOptions::default(),
                    title: None,
                    group: None,
                    page: crate::session_state::testing::page(pane("/usr"), 0),
                },
            ],
        };
        session_state::save(&file, &snapshot).unwrap();

        let (app, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.w.active, 1);
        assert_eq!(app.w.tabs[0].panes.len(), 3);
        assert_eq!(app.w.tabs[1].panes.len(), 1);
        // Ratios and nesting survive.
        let rebuilt = Layout::of(app.w.tabs[0].panes.layout());
        assert!(rebuilt.same_shape(&nested), "{rebuilt:?} vs {nested:?}");
        // The focused pane is the second leaf; directories are restored, a vanished one becomes home.
        let handles = session_state::leaf_handles(app.w.tabs[0].panes.layout());
        assert_eq!(app.w.tabs[0].focus(), handles[1]);
        assert!(waits_for_cwd(&app, 0, handles[0], "/usr"));
        assert!(waits_for_cwd(&app, 0, handles[1], "/tmp"));
        let home = std::env::var("HOME").unwrap();
        assert!(waits_for_cwd(&app, 0, handles[2], &home));
        // IDs stay unique across the restored tabs.
        let mut ids: Vec<PaneId> = app
            .w
            .tabs
            .iter()
            .flat_map(|t| t.panes.iter().map(|(_, p)| p.id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn members(count: usize) -> Vec<group::Member> {
        (1..=count)
            .map(|i| group::Member {
                title: format!("host-{i}"),
                program: crate::test_env::sh(),
                args: Vec::new(),
                live: i == 2,
                host: None,
                launch: None,
            })
            .collect()
    }

    /// An app with a group of `count` `sh` panes opened in a second tab.
    fn app_with_group(count: usize, broadcast: bool) -> App {
        let mut app = app();
        let _ = app.open_group(
            "DNS live".to_owned(),
            members(count),
            group::DEFAULT_PER_TAB,
            group::Layout::Distributed,
            broadcast,
        );
        app
    }

    fn pane_screen(app: &App, id: PaneId) -> String {
        let (index, handle) = app.locate(id).expect("pane exists");
        app.w.tabs[index]
            .panes
            .get(handle)
            .unwrap()
            .session
            .visible_text()
    }

    fn pane_has_output(app: &App, id: PaneId, output: &str) -> bool {
        pane_screen(app, id)
            .lines()
            .any(|l| l.ends_with(output) && !l.contains("echo"))
    }

    /// Waits until every pane in `ids` shows `output`.
    fn wait_for_all(app: &App, ids: &[PaneId], output: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if ids.iter().all(|id| pane_has_output(app, *id, output)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// Pane IDs of tab `index` in display order.
    fn tab_panes(app: &App, index: usize) -> Vec<PaneId> {
        let panes = &app.w.tabs[index].panes;
        session_state::leaf_handles(panes.layout())
            .iter()
            .map(|h| panes.get(*h).unwrap().id)
            .collect()
    }

    #[test]
    fn group_opens_even_grids_in_numbered_tabs() {
        let mut app = app_with_group(13, false);
        assert_eq!(app.w.tabs.len(), 3);
        assert_eq!(app.w.active, 1, "the first group tab is shown");
        assert_eq!(
            (app.w.tabs[1].panes.len(), app.w.tabs[2].panes.len()),
            (7, 6)
        );
        let labels: Vec<String> = app
            .w
            .tabs
            .iter()
            .map(|tab| App::tab_label(tab, false))
            .collect();
        assert_eq!(labels[1..], ["DNS live (1/2)", "DNS live (2/2)"]);
        assert_eq!(app.w.tabs[1].group, app.w.tabs[2].group);
        assert!(app.w.tabs[0].group.is_none() && app.w.tabs[0].title.is_none());
        // Members keep their order, titles and flags; the window title shows the host.
        let names: Vec<String> = (1..=2)
            .flat_map(|i| {
                let panes = &app.w.tabs[i].panes;
                session_state::leaf_handles(panes.layout())
                    .into_iter()
                    .map(move |h| panes.get(h).unwrap().name.clone().unwrap())
            })
            .collect();
        assert_eq!(
            names,
            (1..=13).map(|i| format!("host-{i}")).collect::<Vec<_>>()
        );
        let second = app.w.tabs[1]
            .panes
            .iter()
            .find(|(_, p)| p.name.as_deref() == Some("host-2"))
            .unwrap()
            .1;
        assert!(second.live && second.launched);
        assert_eq!(app.title(), "host-1");
        // An even grid: 6 panes in 2 rows of 3, all cells the same size.
        let regions = app.w.tabs[2]
            .panes
            .page()
            .geometry(
                patina_layout::Size {
                    width: 1200.0,
                    height: 800.0,
                },
                0.0,
                false,
            )
            .panes;
        assert_eq!(regions.len(), 6);
        for (_, region) in &regions {
            assert!(
                (region.width - 400.0).abs() < 0.5 && (region.height - 400.0).abs() < 0.5,
                "{region:?}"
            );
        }
        // All in one tab: just the name.
        let _ = app.open_group(
            "web".to_owned(),
            members(4),
            group::DEFAULT_PER_TAB,
            group::Layout::SingleTab,
            false,
        );
        assert_eq!(app.w.tabs.len(), 4);
        assert_eq!(App::tab_label(&app.w.tabs[3], false), "web");
        assert_ne!(app.w.tabs[3].group, app.w.tabs[1].group);
        let regions = app.w.tabs[3]
            .panes
            .page()
            .geometry(
                patina_layout::Size {
                    width: 1000.0,
                    height: 600.0,
                },
                0.0,
                false,
            )
            .panes;
        assert!(regions
            .iter()
            .all(|(_, r)| (r.width - 500.0).abs() < 0.5 && (r.height - 300.0).abs() < 0.5));
        // Nothing to open: nothing happens.
        let _ = app.open_group(
            "empty".to_owned(),
            Vec::new(),
            12,
            group::Layout::Distributed,
            true,
        );
        assert_eq!(app.w.tabs.len(), 4);
    }

    #[test]
    fn broadcast_fans_out_typing_to_included_panes_only() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        assert!(app.w.tabs[1].broadcasting());
        // The badge of the second pane excludes it.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[1]),
        ));
        type_text(&mut app, "echo bc-$((6*7))");
        enter(&mut app);
        assert!(
            wait_for_all(&app, &[ids[0], ids[2]], "bc-42"),
            "{}",
            pane_screen(&app, ids[2])
        );
        assert!(
            !pane_screen(&app, ids[1]).contains("bc-42"),
            "{}",
            pane_screen(&app, ids[1])
        );
        // The first tab is not part of the group and gets nothing.
        assert!(!app.w.tabs[0]
            .panes
            .iter()
            .any(|(_, p)| p.session.visible_text().contains("bc-")));

        // Typing in the excluded pane stays there.
        let handle = app.locate(ids[1]).unwrap().1;
        app.set_focus(handle);
        type_text(&mut app, "echo solo-$((1+1))");
        enter(&mut app);
        assert!(wait_for_all(&app, &[ids[1]], "solo-2"));
        assert!(
            !pane_has_output(&app, ids[0], "solo-2") && !pane_has_output(&app, ids[2], "solo-2")
        );

        // Included again: it receives broadcasts once more.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[1]),
        ));
        type_text(&mut app, "echo all-$((2+2))");
        enter(&mut app);
        assert!(wait_for_all(&app, &ids, "all-4"));

        // Broadcast off: back to a single pane.
        toggle_broadcast(&mut app);
        assert!(!app.w.tabs[1].broadcasting());
        type_text(&mut app, "echo one-$((3+3))");
        enter(&mut app);
        assert!(wait_for_all(&app, &[ids[1]], "one-6"));
        assert!(!pane_has_output(&app, ids[0], "one-6"));
    }

    #[test]
    fn a_click_for_a_program_focuses_its_pane_and_is_never_broadcast() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        let first = app.locate(ids[0]).unwrap().1;
        app.set_focus(first);
        assert_eq!(app.focused().id, ids[0]);
        // Mouse reports are written to the pane under the pointer, as bytes the shell echoes.
        let _ = app.update(Message::View(
            ids[2],
            ViewEvent::Press(b"clk-report".to_vec()),
        ));
        assert_eq!(
            app.focused().id,
            ids[2],
            "the click focuses the pane it hit"
        );
        let end = Instant::now() + Duration::from_secs(5);
        while !pane_screen(&app, ids[2]).contains("clk-report") && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            pane_screen(&app, ids[2]).contains("clk-report"),
            "{}",
            pane_screen(&app, ids[2])
        );
        let _ = app.update(Message::View(
            ids[2],
            ViewEvent::Write(b"mov-report".to_vec()),
        ));
        std::thread::sleep(Duration::from_millis(500));
        for other in [ids[0], ids[1]] {
            let screen = pane_screen(&app, other);
            assert!(
                !screen.contains("clk-report") && !screen.contains("mov-report"),
                "{screen}"
            );
        }
    }

    #[test]
    fn broadcast_toggle_spans_the_whole_group() {
        let mut app = app_with_group(13, false);
        assert_eq!(app.input_targets(Origin::Typed(app.focused().id)).len(), 1);
        // Ctrl+Shift+B in a group tab switches all tabs of the group, not the others.
        toggle_broadcast(&mut app);
        assert!(app.w.tabs[1].broadcasting() && app.w.tabs[2].broadcasting());
        assert!(!app.w.tabs[0].broadcasting());
        let source = app.focused().id;
        assert_eq!(app.input_targets(Origin::Typed(source)).len(), 13);
        // Excluding via the context menu, which offers the matching entry.
        let other = tab_panes(&app, 1)[3];
        let _ = app.update(Message::View(
            other,
            ViewEvent::ContextMenu {
                position: iced::Point::ORIGIN,
                block: None,
            },
        ));
        assert_eq!(app.w.menu.and_then(|m| m.broadcast), Some((other, false)));
        let _ = app.update(Message::Menu(menu::Message::ToggleBroadcastPane(other)));
        assert!(app.w.menu.is_none());
        assert_eq!(app.input_targets(Origin::Typed(source)).len(), 12);
        let _ = app.update(Message::View(
            other,
            ViewEvent::ContextMenu {
                position: iced::Point::ORIGIN,
                block: None,
            },
        ));
        assert_eq!(app.w.menu.and_then(|m| m.broadcast), Some((other, true)));
        // The header bar button opens the menu, whose Stop ends the group's broadcast, from
        // its second tab too.
        app.select_tab(2);
        let _ = app.update(Message::Title(titlebar::Event::ToggleBroadcast));
        assert!(app.w.broadcast_menu.is_some() && app.w.tabs[1].broadcasting());
        enter(&mut app);
        assert!(!app.w.tabs[1].broadcasting() && !app.w.tabs[2].broadcasting());
        let _ = app.update(Message::View(
            other,
            ViewEvent::ContextMenu {
                position: iced::Point::ORIGIN,
                block: None,
            },
        ));
        assert_eq!(app.w.menu.and_then(|m| m.broadcast), None);
        // A plain tab broadcasts on its own.
        app.select_tab(0);
        app.split_focused(Axis::Vertical);
        toggle_broadcast(&mut app);
        assert!(app.w.tabs[0].broadcasting() && !app.w.tabs[1].broadcasting());
        assert_eq!(app.input_targets(Origin::Typed(app.focused().id)).len(), 2);
    }

    #[test]
    fn multi_line_paste_into_several_panes_asks_first() {
        let mut app = app_with_group(2, true);
        let ids = tab_panes(&app, 1);
        // One line goes through right away, to both panes.
        let _ = app.update(Message::Paste(Some("echo pl-$((5*5))".to_owned())));
        assert!(app.w.pending_paste.is_none());
        enter(&mut app);
        assert!(wait_for_all(&app, &ids, "pl-25"));

        // Several lines: a question first; Escape drops the paste.
        let _ = app.update(Message::Paste(Some(
            "echo ml-$((1+6))\necho ml-$((2+6))\n".to_owned(),
        )));
        let pending = app.w.pending_paste.clone().expect("asks first");
        assert_eq!(pending.panes(), 2);
        assert_eq!(
            crate::modules::broadcast::ring::question(&pending),
            "Paste 2 lines into 2 panes?"
        );
        // Other keys do nothing while the question is open.
        type_text(&mut app, "x");
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.pending_paste.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!pane_has_output(&app, ids[0], "ml-7") && !pane_has_output(&app, ids[1], "ml-7"));

        // Asked again; Enter pastes everywhere.
        let _ = app.update(Message::Paste(Some(
            "echo ml-$((1+6))\necho ml-$((2+6))\n".to_owned(),
        )));
        assert!(app.w.pending_paste.is_some());
        enter(&mut app);
        assert!(app.w.pending_paste.is_none());
        assert!(wait_for_all(&app, &ids, "ml-8"));
        assert!(ids.iter().all(|id| pane_has_output(&app, *id, "ml-7")));
        // The dialog's buttons do the same.
        let _ = app.update(Message::Paste(Some("echo bt-1\n".to_owned())));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::CancelPaste,
        ));
        assert!(app.w.pending_paste.is_none());

        // Without broadcast a multi-line paste is a normal paste.
        toggle_broadcast(&mut app);
        let _ = app.update(Message::Paste(Some("echo np-$((4+5))\n".to_owned())));
        assert!(app.w.pending_paste.is_none());
        assert!(wait_for_all(&app, &[ids[0]], "np-9"));
    }

    #[test]
    fn the_enter_that_answers_a_close_question_does_not_send_the_input_line() {
        let mut app = app_with_group(2, false);
        let ids = tab_panes(&app, 1);
        let tab = app.tab().id;
        tab_choice(&mut app, tab, tabmenu::Choice::ToggleProtect);
        chord(&mut app, "I");
        let typed = "echo pc-$((2*3))";
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input(typed.to_owned()),
        ));
        let line = |app: &App| {
            app.w.tabs[1]
                .input_line
                .as_ref()
                .map(|line| line.value.clone())
        };
        // The question comes while the line has the keys: what reaches the field meanwhile
        // (Enter included) changes and sends nothing.
        let _ = app.update(Message::CloseRequested);
        assert!(app.w.pending_close.is_some());
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input(format!("{typed}x")),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert_eq!(line(&app).as_deref(), Some(typed));
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.pending_close.is_none());
        assert_eq!(line(&app).as_deref(), Some(typed));
        // Afterwards the line has the keys again and its Enter sends it.
        assert!(app.w.input_line_focused);
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(
            wait_for_all(&app, &ids, "pc-6"),
            "{}",
            pane_screen(&app, ids[1])
        );
        assert_eq!(line(&app).as_deref(), Some(""));
    }

    #[test]
    fn input_line_sends_the_line_and_enter_to_all_participants() {
        let mut app = app_with_group(2, false);
        let ids = tab_panes(&app, 1);
        // Opening the input line turns broadcast on.
        chord(&mut app, "I");
        assert!(
            app.w.tabs[1].broadcasting()
                && app.w.tabs[1].input_line.is_some()
                && app.w.input_line_focused
        );
        assert_eq!(app.input_targets(Origin::InputLine(app.tab().id)).len(), 2);
        // Keys the field does not take never reach a shell meanwhile.
        let _ = app.update(press(
            Key::Named(Named::Tab),
            Modifiers::empty(),
            Some("\t"),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("echo il-$((2*3))".to_owned()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(
            wait_for_all(&app, &ids, "il-6"),
            "{}",
            pane_screen(&app, ids[1])
        );
        assert_eq!(
            app.w.tabs[1].input_line.as_ref().map(|l| l.value.as_str()),
            Some("")
        );
        // An excluded pane is left out.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[0]),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("echo ex-$((3*3))".to_owned()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(wait_for_all(&app, &[ids[1]], "ex-9"));
        assert!(!pane_has_output(&app, ids[0], "ex-9"));
        // A click into a pane gives the keys back to the terminal.
        let point = alacritty_terminal::index::Point::new(Line(0), Column(0));
        let start = Selecting::Start {
            kind: SelectionType::Simple,
            point,
            side: Side::Left,
        };
        let _ = app.update(Message::View(ids[1], ViewEvent::Select(start)));
        assert!(!app.w.input_line_focused);
        // Broadcast off closes the line.
        toggle_broadcast(&mut app);
        assert!(app.w.tabs[1].input_line.is_none());
        assert!(app
            .input_targets(Origin::InputLine(app.tab().id))
            .is_empty());
        // The shortcut closes it as well.
        chord(&mut app, "I");
        chord(&mut app, "I");
        assert!(app.w.tabs[1].input_line.is_none() && app.w.tabs[1].broadcasting());
    }

    /// Marks a pane as connected to the live host `host`.
    fn make_live(app: &mut App, id: PaneId, host: &str) {
        let pane = app.pane_mut(id).expect("pane exists");
        pane.live = true;
        pane.host = Some(host.to_owned());
    }

    fn ctrl_enter(app: &mut App) {
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::CTRL, None));
    }

    /// Where the shell of pane `id` stands: the cursor's row counted from the top of the
    /// history, and whether that row shows the bare prompt (`$ `) with the cursor after it.
    fn prompt_at_cursor(app: &App, id: PaneId) -> (usize, bool) {
        use alacritty_terminal::grid::Dimensions;
        let term = app.pane_by_id(id).expect("pane exists").session.term.lock();
        let grid = term.grid();
        let cursor = grid.cursor.point;
        let row = &grid[cursor.line];
        let text: String = (0..grid.columns())
            .map(|column| row[Column(column)].c)
            .collect();
        let number = grid.history_size() + usize::try_from(cursor.line.0).unwrap_or(0);
        (number, text.trim_end() == "$" && cursor.column.0 == 2)
    }

    /// Waits until the shell of each pane shows a bare prompt, below the given row if there is
    /// one (rows as `prompt_at_cursor` counts them). Keys must wait for that: a shell that is
    /// still starting or handling an interrupt can lose them. bash as `sh` even dies of a
    /// Ctrl+C that comes before it has set up its signal handlers, and one that comes while it
    /// starts eats the first key of the next line. Returns a pane that still has no such
    /// prompt after 5 s.
    fn wait_for_prompts(app: &App, panes: &[(PaneId, Option<usize>)]) -> Option<PaneId> {
        let fresh = |(id, below): &(PaneId, Option<usize>)| {
            let (row, bare) = prompt_at_cursor(app, *id);
            bare && below.is_none_or(|below| row > below)
        };
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if panes.iter().all(fresh) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panes.iter().find(|&pane| !fresh(pane)).map(|(id, _)| *id)
    }

    /// Waits until the shells of `ids` have started and show their first prompt.
    fn wait_until_started(app: &App, ids: &[PaneId]) {
        let panes: Vec<(PaneId, Option<usize>)> = ids.iter().map(|id| (*id, None)).collect();
        if let Some(id) = wait_for_prompts(app, &panes) {
            panic!("no prompt:\n{}", pane_screen(app, id));
        }
    }

    /// The shell's line in pane `id` up to the cursor, with the rows before it that it
    /// continues (a long line wraps).
    fn text_before_cursor(app: &App, id: PaneId) -> String {
        use alacritty_terminal::grid::Dimensions;
        use alacritty_terminal::term::cell::Flags;
        let term = app.pane_by_id(id).expect("pane exists").session.term.lock();
        let grid = term.grid();
        let row_text = |line: Line, end: usize| -> String {
            let row = &grid[line];
            (0..end.min(grid.columns()))
                .map(|column| &row[Column(column)])
                .filter(|cell| !cell.flags.contains(Flags::WIDE_CHAR_SPACER))
                .map(|cell| cell.c)
                .collect()
        };
        let cursor = &grid.cursor;
        // At the end of a full row the cursor stays on its last character.
        let end = cursor.point.column.0 + usize::from(cursor.input_needs_wrap);
        let mut line = cursor.point.line;
        let mut text = row_text(line, end);
        while line > grid.topmost_line()
            && grid[Line(line.0 - 1)][Column(grid.columns() - 1)]
                .flags
                .contains(Flags::WRAPLINE)
        {
            line.0 -= 1;
            text.insert_str(0, &row_text(line, grid.columns()));
        }
        text
    }

    /// Waits until the shells of `ids` have taken in the keys sent so far: the screen shows
    /// the prompt and the line Patina knows a shell has (when it knows it) and has not changed
    /// for a moment, or has not changed for a longer moment. A Ctrl+C must wait for that:
    /// bash (5.3) loses an interrupt that comes while readline is still busy with earlier
    /// keys (it echoes `^C` but keeps the line and prints no new prompt). The prompt belongs
    /// to the check because keys that come before it are echoed twice, by the terminal at
    /// once and by readline after the prompt.
    fn wait_for_echo(app: &App, ids: &[PaneId]) {
        let snapshot = |id: PaneId| {
            let cursor = app
                .pane_by_id(id)
                .expect("pane exists")
                .session
                .term
                .lock()
                .grid()
                .cursor
                .point;
            (pane_screen(app, id), cursor)
        };
        let mut last: Vec<_> = ids
            .iter()
            .map(|id| (snapshot(*id), Instant::now()))
            .collect();
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
            let mut ready = true;
            for (id, (seen, since)) in ids.iter().zip(last.iter_mut()) {
                let now = snapshot(*id);
                if now != *seen {
                    (*seen, *since) = (now, Instant::now());
                }
                let line = &app.pane_by_id(*id).expect("pane exists").line;
                let echoed = !line.uncertain()
                    && text_before_cursor(app, *id).ends_with(&format!("$ {}", line.line()));
                let quiet = since.elapsed();
                ready &= quiet >= Duration::from_millis(if echoed { 40 } else { 300 });
            }
            if ready {
                return;
            }
        }
    }

    /// Ctrl+C once the shells have taken in the keys before it, then waits until every pane
    /// it went to shows a fresh prompt (keys typed before that may be discarded along with
    /// the interrupted line).
    fn ctrl_c(app: &mut App) {
        let targets = app.input_targets(Origin::Typed(app.focused().id));
        wait_for_echo(app, &targets);
        let panes: Vec<(PaneId, Option<usize>)> = targets
            .into_iter()
            .map(|id| (id, Some(prompt_at_cursor(app, id).0)))
            .collect();
        let _ = app.update(press(
            Key::Character("c".into()),
            Modifiers::CTRL,
            Some("\u{3}"),
        ));
        if let Some(id) = wait_for_prompts(app, &panes) {
            panic!("no fresh prompt after Ctrl+C:\n{}", pane_screen(app, id));
        }
    }

    /// Nothing shows up in `ids` for a moment.
    fn stays_silent(app: &App, ids: &[PaneId], output: &str) -> bool {
        std::thread::sleep(Duration::from_millis(300));
        ids.iter().all(|id| !pane_has_output(app, *id, output))
    }

    #[test]
    fn input_line_asks_before_dangerous_commands_on_live_hosts_only() {
        let mut app = app_with_group(2, false);
        let ids = tab_panes(&app, 1);
        chord(&mut app, "I");
        // `members` marks the second member live; here only the first one is.
        app.pane_mut(ids[1]).unwrap().live = false;
        make_live(&mut app, ids[0], "dns-live-01");
        let line = "echo il-$((4*4)); rm -rf /tmp/patina-guard-none";
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input(line.to_owned()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        let pending = app.w.pending_run.clone().expect("asks first");
        assert_eq!(pending.warning.hosts, ["dns-live-01"]);
        assert_eq!(pending.warning.rule, "rm -rf");
        assert_eq!(
            pending.targets, ids,
            "both panes would get it, only one is live"
        );
        assert_eq!(
            guard::question(&pending),
            format!("Run “{line}” on 1 live host?")
        );
        // Typing in the field and another Enter change nothing while it is open.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("x".to_owned()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert_eq!(app.w.pending_run, Some(pending));
        // Enter is Cancel: nothing is sent, the text stays in the input line.
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert_eq!(
            app.w.tabs[1].input_line.as_ref().map(|l| l.value.as_str()),
            Some(line)
        );
        assert!(app.w.input_line_focused);
        assert!(stays_silent(&app, &ids, "il-16"));
        // Escape cancels as well.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(app.w.pending_run.is_some());
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.pending_run.is_none());
        // Ctrl+Enter runs it on every participating pane and empties the field.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        ctrl_enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &ids, "il-16"));
        assert_eq!(
            app.w.tabs[1].input_line.as_ref().map(|l| l.value.as_str()),
            Some("")
        );
        // A harmless line on the live host goes straight through.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input("echo ok-$((2+3))".to_owned()),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &ids, "ok-5"));
        // Without live panes a dangerous line never asks (a host that matches the live
        // pattern counts as live).
        let pane = app.pane_mut(ids[0]).unwrap();
        pane.live = false;
        pane.host = Some("dns-01".to_owned());
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input(
                "echo nl-$((3+4)); rm -rf /tmp/patina-guard-none".to_owned(),
            ),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &ids, "nl-7"));
        // An empty rule list never asks either.
        make_live(&mut app, ids[0], "dns-live-01");
        app.settings.broadcast.confirm_commands.clear();
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Input(
                "echo nr-$((4+4)); rm -rf /tmp/patina-guard-none".to_owned(),
            ),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::Submit,
        ));
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &ids, "nr-8"));
    }

    #[test]
    fn typing_a_dangerous_command_into_a_live_pane_is_held_back() {
        let mut app = app();
        let id = app.focused().id;
        make_live(&mut app, id, "web-live-1");
        // Broadcast is off: the single live pane still asks.
        type_text(
            &mut app,
            "echo held-$((3*3)); rm -rf /tmp/patina-guard-none",
        );
        assert!(app.w.pending_run.is_none(), "only Enter can run a command");
        enter(&mut app);
        let pending = app.w.pending_run.clone().expect("Enter is held back");
        assert_eq!(pending.origin, Origin::Typed(id));
        assert_eq!(pending.bytes, b"\r");
        assert_eq!(pending.warning.hosts, ["web-live-1"]);
        assert!(stays_silent(&app, &[id], "held-9"));
        // Other keys do nothing meanwhile.
        type_text(&mut app, "zz");
        assert_eq!(app.w.pending_run.as_ref(), Some(&pending));
        // Run sends the held Enter: the command runs.
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &[id], "held-9"));
        assert_eq!(app.focused().line.line(), "", "the line was submitted");

        // Cancel drops the Enter only: the text stays on the shell's line.
        type_text(
            &mut app,
            "echo kept-$((2*5)); rm -fr /tmp/patina-guard-none",
        );
        enter(&mut app);
        assert!(app.w.pending_run.is_some());
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert!(app.w.pending_run.is_none());
        assert!(stays_silent(&app, &[id], "kept-10"));
        assert_eq!(
            app.focused().line.line(),
            "echo kept-$((2*5)); rm -fr /tmp/patina-guard-none"
        );
        // Asked again on the next Enter, which (in the dialog) cancels.
        enter(&mut app);
        assert!(app.w.pending_run.is_some());
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        // Ctrl+C clears the line; harmless commands run without a question.
        ctrl_c(&mut app);
        assert_eq!(app.focused().line.line(), "");
        type_text(&mut app, "echo free-$((1+4))");
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(
            wait_for_all(&app, &[id], "free-5"),
            "{}",
            pane_screen(&app, id)
        );
        assert!(!pane_has_output(&app, id, "kept-10"));

        // After a key Patina cannot follow, the known part is still checked.
        type_text(&mut app, "echo unc-$((5+6)); rm -rf /tmp/patina-guard-none");
        let _ = app.update(press(
            Key::Named(Named::Tab),
            Modifiers::empty(),
            Some("\t"),
        ));
        assert!(app.focused().line.uncertain());
        enter(&mut app);
        let pending = app
            .w
            .pending_run
            .clone()
            .expect("the known part is dangerous");
        assert!(pending.warning.uncertain);
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        ctrl_c(&mut app);
        // A pane that is not live never asks.
        app.focused_mut().live = false;
        app.focused_mut().host = None;
        type_text(
            &mut app,
            "echo nolive-$((6+6)); rm -rf /tmp/patina-guard-none",
        );
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &[id], "nolive-12"));
    }

    #[test]
    fn broadcast_with_live_and_other_panes_asks_once() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        // `members` marks the second member live; give it (and the third) a host.
        assert!(app.pane_by_id(ids[1]).unwrap().live);
        make_live(&mut app, ids[1], "db-live-2");
        make_live(&mut app, ids[2], "db-live-3");
        type_text(
            &mut app,
            "echo bc-$((5+5)); env rm -r -f /tmp/patina-guard-none",
        );
        enter(&mut app);
        let pending = app
            .w
            .pending_run
            .clone()
            .expect("asks once for the whole broadcast");
        assert_eq!(pending.warning.hosts, ["db-live-2", "db-live-3"]);
        assert_eq!(pending.warning.rule, "rm -rf");
        assert_eq!(pending.targets, ids);
        assert!(guard::question(&pending).ends_with("on 2 live hosts?"));
        assert!(stays_silent(&app, &ids, "bc-10"));
        let _ = app.update(Message::Guard(guard::Msg::Run));
        assert!(app.w.pending_run.is_none(), "one answer covers every pane");
        assert!(wait_for_all(&app, &ids, "bc-10"));
        // An excluded live pane takes no part, so nothing asks.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[1]),
        ));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[2]),
        ));
        type_text(&mut app, "echo ex-$((7+7)); rm -rf /tmp/patina-guard-none");
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &[ids[0]], "ex-14"));
    }

    #[test]
    fn line_buffers_follow_what_each_pane_receives() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        let line = |app: &App, id: PaneId| app.pane_by_id(id).unwrap().line.line().to_owned();
        // The Ctrl+C below must not reach shells that are still starting.
        wait_until_started(&app, &ids);
        // Broadcast typing reaches every participant's buffer.
        type_text(&mut app, "abc");
        assert!(ids.iter().all(|id| line(&app, *id) == "abc"));
        ctrl_c(&mut app);
        assert!(ids.iter().all(|id| line(&app, *id).is_empty()));
        // Typing in an excluded pane only reaches that pane's buffer.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[2]),
        ));
        let handle = app.locate(ids[2]).unwrap().1;
        app.set_focus(handle);
        type_text(&mut app, "rm -rf ");
        assert_eq!(line(&app, ids[2]), "rm -rf ");
        assert!(line(&app, ids[0]).is_empty() && line(&app, ids[1]).is_empty());
        // Included again, it gets the rest of a broadcast line on top of its own
        // part: only there does the line become dangerous.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[2]),
        ));
        make_live(&mut app, ids[0], "a-live-1");
        make_live(&mut app, ids[2], "c-live-3");
        let first = app.locate(ids[0]).unwrap().1;
        app.set_focus(first);
        type_text(&mut app, "/tmp/patina-guard-none");
        assert_eq!(line(&app, ids[0]), "/tmp/patina-guard-none");
        assert_eq!(line(&app, ids[2]), "rm -rf /tmp/patina-guard-none");
        enter(&mut app);
        let pending = app
            .w
            .pending_run
            .clone()
            .expect("the third pane would run rm -rf");
        assert_eq!(pending.warning.hosts, ["c-live-3"]);
        assert_eq!(pending.warning.line, "rm -rf /tmp/patina-guard-none");
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        ctrl_c(&mut app);
        assert!(ids.iter().all(|id| line(&app, *id).is_empty()));
        // A paste is fed as well (here without bracketed paste mode).
        let _ = app.update(Message::Paste(Some("xy".to_owned())));
        assert!(ids.iter().all(|id| line(&app, *id) == "xy"));
        ctrl_c(&mut app);
    }

    #[test]
    fn dangerous_paste_into_a_live_pane_asks() {
        let mut app = app();
        let id = app.focused().id;
        make_live(&mut app, id, "web-live-1");
        // The Ctrl+C below must not reach a shell that is still starting.
        wait_until_started(&app, &[id]);
        // Without a line break nothing runs yet, so nothing asks.
        let _ = app.update(Message::Paste(Some(
            "rm -rf /tmp/patina-guard-none".to_owned(),
        )));
        assert!(app.w.pending_run.is_none());
        ctrl_c(&mut app);
        let text = "echo pp-$((2*4))\nrm -rf /tmp/patina-guard-none\n";
        let _ = app.update(Message::Paste(Some(text.to_owned())));
        let pending = app.w.pending_run.clone().expect("asks first");
        assert!(app.w.pending_paste.is_none());
        assert_eq!(pending.origin, Origin::Paste(id));
        assert_eq!(pending.warning.line, "rm -rf /tmp/patina-guard-none");
        assert_eq!(
            guard::paste_note(&pending),
            None,
            "a single pane needs no paste question"
        );
        assert!(stays_silent(&app, &[id], "pp-8"));
        ctrl_enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for_all(&app, &[id], "pp-8"));

        // A control character inside the command name is dropped before the guard looks
        // (the delivery drops it too, so the shell would run `rm`).
        for hidden in ['\u{1}', '\u{7f}', '\u{85}', '\u{1b}'] {
            let text = format!("r{hidden}m -rf /tmp/patina-guard-none\n");
            let _ = app.update(Message::Paste(Some(text)));
            let pending = app.w.pending_run.clone().expect("asks first");
            assert_eq!(
                pending.warning.line, "rm -rf /tmp/patina-guard-none",
                "{hidden:?}"
            );
            let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
            assert!(app.w.pending_run.is_none());
        }

        // Into a broadcast: one dialog covers the multi-line paste and the live host.
        let mut app = app_with_group(2, true);
        let ids = tab_panes(&app, 1);
        make_live(&mut app, ids[1], "db-live-2");
        let _ = app.update(Message::Paste(Some(
            "echo mp-$((3*3))\ndd if=/dev/null of=/dev/null count=0\n".to_owned(),
        )));
        let pending = app.w.pending_run.clone().expect("asks first");
        assert!(app.w.pending_paste.is_none(), "one dialog, not two");
        assert_eq!(
            guard::paste_note(&pending).as_deref(),
            Some("Paste 2 lines into 2 panes?")
        );
        assert_eq!(pending.warning.hosts, ["db-live-2"]);
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.pending_run.is_none());
        assert!(stays_silent(&app, &ids, "mp-9"));
        // A harmless multi-line paste gets the plain paste question.
        let _ = app.update(Message::Paste(Some("echo a\necho b\n".to_owned())));
        assert!(app.w.pending_run.is_none() && app.w.pending_paste.is_some());
    }

    #[test]
    fn live_pattern_change_reevaluates_live() {
        let mut app = app();
        let member = |title: &str, host: Option<&str>| group::Member {
            title: title.to_owned(),
            program: crate::test_env::sh(),
            args: Vec::new(),
            live: false,
            host: host.map(str::to_owned),
            launch: None,
        };
        let members = vec![
            member("root@prod-db1", Some("prod-db1")),
            member("web-live-1", Some("web-live-1")),
            member("shell", None),
        ];
        let _ = app.open_group(
            "mixed".to_owned(),
            members,
            group::DEFAULT_PER_TAB,
            group::Layout::Distributed,
            false,
        );
        let ids = tab_panes(&app, 1);
        assert_eq!(
            app.pane_by_id(ids[0]).unwrap().host.as_deref(),
            Some("prod-db1"),
            "the host is kept without the user"
        );
        // A pane without a host keeps its flag whatever the pattern.
        app.pane_mut(ids[2]).unwrap().live = true;
        let live = |app: &App| {
            ids.iter()
                .map(|id| app.pane_by_id(*id).unwrap().live)
                .collect::<Vec<_>>()
        };
        let mut settings = app.settings.clone();
        settings.broadcast.live_pattern = "prod-*".to_owned();
        let _ = app.update(Message::settings_changed(settings.clone()));
        assert_eq!(live(&app), [true, false, true]);
        assert!(app.pane_by_id(ids[0]).unwrap().has_strip(false));
        settings.broadcast.live_pattern = "-live-, prod-*".to_owned();
        let _ = app.update(Message::settings_changed(settings.clone()));
        assert_eq!(live(&app), [true, true, true]);
        settings.broadcast.live_pattern = String::new();
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(live(&app), [false, false, true]);
    }

    #[test]
    fn the_header_row_follows_the_user_and_host_of_the_newest_prompt() {
        let mut app = quiet_app();
        let id = app.focused().id;
        let label = |app: &App| {
            app.focused()
                .prompt
                .current()
                .map(userhost::Identity::label)
        };
        let feed = |app: &mut App, text: &str| {
            blocks::tests::feed_session(&app.focused().session, text);
            let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        };
        feed(&mut app, "Last login from bob@example.com\r\n");
        assert_eq!(label(&app), None);
        assert!(!app.focused().has_strip(false));
        feed(&mut app, "chris@laptop:~$ ");
        assert_eq!(label(&app).as_deref(), Some("chris@laptop"));
        assert!(app.focused().has_strip(false), "the label brings the row");
        // sudo -i, then an ssh hop to a live host: the newest prompt decides.
        feed(&mut app, "sudo -i\r\nroot@laptop:~# ");
        assert_eq!(label(&app).as_deref(), Some("root@laptop"));
        feed(&mut app, "ssh web-live-01\r\nadmin@web-live-01:~$ ");
        let identity = app.focused().prompt.current().unwrap().clone();
        assert_eq!(identity.label(), "admin@web-live-01");
        assert_eq!(
            userhost::tone(&identity, &app.settings.broadcast.live_pattern, false),
            userhost::Tone::Live
        );
        // Switched off: no label and no row; output brings nothing back.
        let mut settings = app.settings.clone();
        settings.terminal.highlight_user_host = false;
        let _ = app.update(Message::settings_changed(settings.clone()));
        assert_eq!(label(&app), None);
        assert!(!app.focused().has_strip(false));
        feed(&mut app, "exit\r\nchris@laptop:~$ ");
        assert_eq!(label(&app), None);
        // On again: the prompt at the cursor is read right away.
        settings.terminal.highlight_user_host = true;
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(label(&app).as_deref(), Some("chris@laptop"));
        assert!(app.focused().has_strip(false));
    }

    #[test]
    fn prompts_of_hidden_tabs_and_busy_terminals_are_read_later() {
        let mut app = quiet_app();
        let hidden = app.focused().id;
        let first_tab = app.w.tabs[0].id;
        chord(&mut app, "T");
        assert_eq!(app.w.active, 1);
        let pane = |app: &App| {
            app.w.tabs[0]
                .panes
                .iter()
                .next()
                .unwrap()
                .1
                .prompt
                .current()
                .cloned()
        };
        blocks::tests::feed_session(
            &app.w.tabs[0].panes.iter().next().unwrap().1.session,
            "root@db1:~# ",
        );
        let _ = app.update(Message::Term(hidden, TermEvent::Wakeup));
        assert_eq!(pane(&app), None, "a hidden tab's terminal is not looked at");
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(first_tab)));
        assert_eq!(pane(&app).map(|id| id.label()).as_deref(), Some("root@db1"));
        // While another thread holds the terminal, the wake-up does not wait for it.
        let term = Arc::clone(&app.focused().session.term);
        let (locked_tx, locked_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = term.lock();
            locked_tx.send(()).unwrap();
            let _ = done_rx.recv_timeout(Duration::from_secs(3));
        });
        locked_rx.recv().unwrap();
        // Without any housekeeping chore (no session to remember, no host history).
        app.settings.general.restore_session = false;
        app.settings.hosts.history = false;
        assert!(!app.housekeeping_wanted());
        assert!(!app.prompt_retry_wanted());
        let started = Instant::now();
        let _ = app.update(Message::Term(hidden, TermEvent::Wakeup));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(app.focused().prompt_due, "noted for later");
        assert!(app.prompt_retry_wanted(), "a timer looks again");
        let _ = app.update(Message::PromptTick);
        assert!(app.focused().prompt_due, "still busy");
        let _ = done_tx.send(());
        holder.join().unwrap();
        blocks::tests::feed_session(&app.focused().session, "exit\r\nchris@laptop:~$ ");
        let _ = app.update(Message::PromptTick);
        assert!(!app.focused().prompt_due);
        assert!(!app.prompt_retry_wanted(), "the timer stops again");
        assert_eq!(
            pane(&app).map(|id| id.label()).as_deref(),
            Some("chris@laptop")
        );
        // Housekeeping still catches up too.
        blocks::tests::feed_session(&app.focused().session, "exit\r\nroot@db1:~# ");
        app.focused_mut().prompt_due = true;
        let _ = app.update(Message::Housekeeping);
        assert!(!app.focused().prompt_due);
        assert_eq!(pane(&app).map(|id| id.label()).as_deref(), Some("root@db1"));
    }

    #[test]
    fn group_tabs_survive_the_session_snapshot() {
        let dir = state_dir("group");
        let file = dir.join("patina").join("session.json");
        let mut app = app_with_group(13, true);
        // A user-named pane in a plain tab keeps its name.
        app.select_tab(0);
        app.focused_mut().name = Some("mine".to_owned());
        let snapshot = app.snapshot();
        assert_eq!(snapshot.tabs.len(), 3);
        assert_eq!(snapshot.tabs[1].title.as_deref(), Some("DNS live (1/2)"));
        assert_eq!(snapshot.tabs[0].title, None);
        session_state::save(&file, &snapshot).unwrap();
        let (restored, _task) = App::with_state(sh(), Some(file), true);
        assert_eq!(restored.w.tabs.len(), 3);
        let labels: Vec<String> = restored
            .w
            .tabs
            .iter()
            .map(|tab| App::tab_label(tab, false))
            .collect();
        assert_eq!(labels, ["mine", "DNS live (1/2)", "DNS live (2/2)"]);
        assert_eq!(restored.w.tabs[1].panes.len(), 7);
        // Members started without a host launch come back as plain shells without
        // their program's name; their tabs form one group again, broadcast off.
        assert!(restored.w.tabs[1]
            .panes
            .iter()
            .all(|(_, p)| p.name.is_none() && !p.launched && p.session.has_process()));
        assert!(
            restored.w.tabs[1].group.is_some()
                && restored.w.tabs[1].group == restored.w.tabs[2].group
        );
        assert!(restored.w.tabs[0].group.is_none());
        assert!(restored.w.tabs.iter().all(|t| !t.broadcasting()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Number of host launches saved in `layout`.
    fn saved_launches(layout: &session_state::testing::Layout) -> usize {
        match layout {
            session_state::testing::Layout::Pane { launch, .. } => usize::from(launch.is_some()),
            session_state::testing::Layout::Split { a, b, .. } => {
                saved_launches(a) + saved_launches(b)
            }
        }
    }

    /// A pane of `app` by its name.
    fn pane_named<'a>(app: &'a App, name: &str) -> &'a Pane {
        app.w
            .tabs
            .iter()
            .flat_map(|tab| tab.panes.iter().map(|(_, pane)| pane))
            .find(|pane| pane.name.as_deref() == Some(name))
            .unwrap()
    }

    #[test]
    fn host_panes_and_groups_come_back_disconnected() {
        let dir = state_dir("hosts");
        let file = dir.join("patina").join("session.json");
        let mut app = app();
        launch_script(&mut app, "read line");
        // A single host beside the shell of the first tab, and a group of three over two tabs.
        let _ = open_host(&mut app, "web01");
        app.settings.hosts.per_tab = 2;
        let names = ["db1", "db2-live-1", "db3"];
        let _ = app.open_hosts(
            "db".to_owned(),
            names.iter().map(|name| test_host(name)).collect(),
            None,
        );
        assert_eq!(app.w.tabs.len(), 3);
        assert!(app.w.tabs[1].broadcasting() && app.w.tabs[1].group.is_some());
        let db3 = pane_named(&app, "db3").id;
        app.pane_mut(db3).unwrap().broadcast_excluded = true;
        let snapshot = app.snapshot();
        let launches: usize = snapshot
            .tabs
            .iter()
            .map(|tab| saved_launches(&session_state::testing::tree(tab)))
            .sum();
        assert_eq!(launches, 4, "the shell beside web01 is no host pane");
        let group = snapshot.tabs[1].group.clone().unwrap();
        assert_eq!(
            (group.name.as_str(), group.index, group.count),
            ("db", 0, 2)
        );
        assert_eq!(
            snapshot.tabs[2]
                .group
                .as_ref()
                .map(|g| (g.key, g.index, g.count)),
            Some((group.key, 1, 2))
        );
        // No command line, no program, no credentials in the file.
        let json = serde_json::to_string(&snapshot).unwrap();
        assert!(
            !json.contains("read line")
                && !json.contains(&crate::test_env::sh())
                && !json.contains("\"--\""),
            "{json}"
        );
        session_state::save(&file, &snapshot).unwrap();

        let (mut restored, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!(restored.w.tabs.len(), 3);
        assert_eq!(restored.w.active, 1);
        // Nothing connects by itself: every host pane waits without a process.
        let waiting: Vec<&Pane> = ["admin@web01", "db1", "db2-live-1", "db3"]
            .iter()
            .map(|name| pane_named(&restored, name))
            .collect();
        for pane in &waiting {
            assert_eq!(pane.status, connection::Status::Disconnected);
            assert!(!pane.session.has_process() && pane.launched);
        }
        assert_eq!(
            waiting[0].launch,
            Some(connection::Launch {
                host: "web01".into(),
                user: Some("admin".into()),
                connect: hosts::Connect::Ssh
            })
        );
        assert_eq!(waiting[0].host.as_deref(), Some("web01"));
        assert_eq!(
            waiting.iter().map(|pane| pane.live).collect::<Vec<_>>(),
            [false, false, true, false]
        );
        assert_eq!(
            waiting
                .iter()
                .map(|pane| pane.broadcast_excluded)
                .collect::<Vec<_>>(),
            [false, false, false, true]
        );
        // The shell beside the single host is a running shell.
        let shell = restored.w.tabs[0]
            .panes
            .iter()
            .map(|(_, pane)| pane)
            .find(|pane| pane.launch.is_none())
            .unwrap();
        assert!(shell.session.has_process() && shell.status.is_running());
        // The group spans both tabs again, under a fresh id; broadcast is off everywhere.
        let labels: Vec<String> = restored
            .w
            .tabs
            .iter()
            .map(|tab| App::tab_label(tab, false))
            .collect();
        assert_eq!(labels[1..], ["db (1/2)", "db (2/2)"]);
        assert!(
            restored.w.tabs[1].group.is_some()
                && restored.w.tabs[1].group == restored.w.tabs[2].group
        );
        assert_eq!(restored.w.tabs[1].group.as_ref().unwrap().name, "db");
        assert!(restored.w.tabs[0].group.is_none());
        assert!(restored.w.tabs.iter().all(|tab| !tab.broadcasting()));
        assert_eq!(
            restored.next_group_id,
            restored.w.tabs[1].group.as_ref().unwrap().id + 1
        );
        // Saved again, the group tabs describe the same thing.
        assert_eq!(restored.snapshot().tabs[1..], snapshot.tabs[1..]);
        let _ = restored.view();
        // "Connect all" from the second group tab connects the whole group, not the single host.
        launch_script(&mut restored, "read line");
        restored.select_tab(2);
        let _ = restored.view();
        let in_second = tab_panes(&restored, 2)[0];
        let _ = restored.update(Message::Connection(connection::Msg::ConnectAll(in_second)));
        let group_ids: Vec<PaneId> = tab_panes(&restored, 1)
            .into_iter()
            .chain(tab_panes(&restored, 2))
            .collect();
        assert_eq!(group_ids.len(), 3);
        for id in &group_ids {
            assert_eq!(status_of(&restored, *id), connection::Status::Running);
            assert!(restored.pane_by_id(*id).unwrap().session.has_process());
        }
        let web = pane_named(&restored, "admin@web01").id;
        assert_eq!(status_of(&restored, web), connection::Status::Disconnected);
        assert!(!restored.pane_by_id(web).unwrap().session.has_process());
        // Enter connects the single pane.
        restored.select_tab(0);
        let handle = restored.locate(web).unwrap().1;
        restored.set_focus(handle);
        enter(&mut restored);
        assert_eq!(status_of(&restored, web), connection::Status::Running);
        assert!(restored.pane_by_id(web).unwrap().session.has_process());
        assert_eq!(
            restored.pane_by_id(web).unwrap().name.as_deref(),
            Some("admin@web01")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_and_tampered_session_files_restore_plain_shells() {
        let dir = state_dir("old-tampered");
        let file = dir.join("session.json");
        // A file written before groups and host panes were kept.
        std::fs::write(
            &file,
            session_state::testing::upgrade(
                r#"{"version":1,"active":0,"tabs":[{"title":"db (1/2)","focus":0,"layout":{"type":"pane","cwd":"/tmp","name":"db1"}}]}"#,
            ),
        )
        .unwrap();
        let (app, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!(app.w.tabs.len(), 1);
        let pane = app.focused();
        assert!(
            pane.launch.is_none()
                && !pane.launched
                && pane.status.is_running()
                && pane.session.has_process()
        );
        assert_eq!(pane.name.as_deref(), Some("db1"));
        assert_eq!(app.w.tabs[0].title.as_deref(), Some("db (1/2)"));
        assert!(app.w.tabs[0].group.is_none() && !app.w.tabs[0].broadcasting());
        // A host name altered in the file is dropped: the pane is a plain shell.
        let app = app_with_host();
        let json = serde_json::to_string(&app.snapshot()).unwrap();
        assert!(json.contains("\"web01\""));
        std::fs::write(
            &file,
            json.replace("\"web01\"", "\"-oProxyCommand=touch /tmp/x\""),
        )
        .unwrap();
        let (tampered, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!(tampered.w.tabs[0].panes.len(), 2);
        for (_, pane) in tampered.w.tabs[0].panes.iter() {
            assert!(
                pane.launch.is_none()
                    && pane.host.is_none()
                    && pane.status.is_running()
                    && pane.session.has_process()
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An app with one host pane (`admin@web01`, never started for real) beside its shell.
    fn app_with_host() -> App {
        let mut app = app();
        launch_script(&mut app, "read line");
        let _ = open_host(&mut app, "web01");
        app
    }

    #[test]
    fn a_second_window_starts_fresh_and_leaves_the_session_alone() {
        let dir = state_dir("second-window");
        let file = dir.join("state").join("patina").join("session.json");
        // The first window owns the session and has saved its layout.
        let (first_file, first_lock) = claim_session(Some(file.clone()));
        assert_eq!(first_file.as_deref(), Some(file.as_path()));
        assert!(first_lock.is_some());
        let (mut first, _task) = App::with_state(sh(), first_file, true);
        chord(&mut first, "T");
        first.save_session();
        let saved = std::fs::read(&file).unwrap();
        // A second window gets no session file: one fresh tab, and nothing is written.
        let (second_file, second_lock) = claim_session(Some(file.clone()));
        assert!(second_file.is_none() && second_lock.is_none());
        let (mut second, _task) = App::with_state(sh(), second_file, true);
        assert_eq!(second.w.tabs.len(), 1);
        chord(&mut second, "T");
        chord(&mut second, "T");
        second.save_session();
        let _ = second.update(Message::Housekeeping);
        assert_eq!(std::fs::read(&file).unwrap(), saved);
        // Once the first one has ended, the next window owns the session again (a child another
        // test forks in this moment holds a copy of the lock until it runs its program).
        drop(first_lock);
        let until = Instant::now() + Duration::from_secs(10);
        while claim_session(Some(file.clone())).0.is_none() {
            assert!(Instant::now() < until, "the session stays taken");
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_session_write_is_retried_on_quit() {
        let dir = state_dir("retry");
        // A file where the state directory should be makes every write fail.
        let blocker = dir.join("state");
        std::fs::write(&blocker, "x").unwrap();
        let file = blocker.join("patina").join("session.json");
        let (mut app, _task) = App::with_state(sh(), Some(file.clone()), true);
        let _ = app.update(Message::Housekeeping);
        assert!(
            app.last_saved.is_none(),
            "a failed write does not count as saved"
        );
        let error = app.session_error.clone();
        assert!(error.is_some());
        let _ = app.update(Message::Housekeeping);
        assert_eq!(
            app.session_error, error,
            "the same error is remembered, not logged again"
        );
        // The problem goes away: quitting writes the session.
        std::fs::remove_file(&blocker).unwrap();
        let _ = app.update(Message::CloseRequested);
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 1);
        assert!(app.last_saved.is_some() && app.session_error.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_quit_signal_saves_the_session_and_finishes_recordings_without_asking() {
        let dir = state_dir("signal");
        let file = dir.join("state").join("patina").join("session.json");
        let (mut app, _task) = App::with_state(sh(), Some(file.clone()), true);
        set_recording_dir(&mut app, &dir);
        app.new_tab();
        // A protected tab would ask on a close; nobody answers a signal.
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let id = app.focused().id;
        let _ = app.start_recording(id);
        let path = recording_path(&app, id);
        type_text(&mut app, "echo signal-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "signal-42"), "{}", screen(&app));
        let _ = app.update(Message::QuitSignal);
        assert!(app.w.pending_close.is_none(), "no question");
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 2);
        let text = ended_recording(&path);
        assert!(
            text.lines().any(|line| line.ends_with(" | signal-42")),
            "{text}"
        );
        assert!(text.contains("# Ended: "), "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_or_disabled_restore_opens_one_fresh_tab() {
        let dir = state_dir("fallback");
        let file = dir.join("session.json");
        std::fs::write(&file, "{ broken").unwrap();
        let (app, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!((app.w.tabs.len(), app.w.tabs[0].panes.len()), (1, 1));

        let (good, _task) = App::with_state(sh(), None, true);
        let mut saved = good.snapshot();
        saved.tabs.push(saved.tabs[0].clone());
        session_state::save(&file, &saved).unwrap();
        let (disabled, _task) = App::with_state(sh(), Some(file.clone()), false);
        assert_eq!(disabled.w.tabs.len(), 1);
        let (enabled, _task) = App::with_state(sh(), Some(file), true);
        assert_eq!(enabled.w.tabs.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_is_saved_on_ticks_and_on_close_request() {
        let dir = state_dir("save");
        let file = dir.join("state").join("patina").join("session.json");
        let (mut app, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert!(!file.exists(), "nothing is written before the first save");
        app.split_focused(Axis::Vertical);
        let _ = app.update(Message::Housekeeping);
        let saved = session_state::load(&file).unwrap();
        assert_eq!((saved.tabs.len(), saved.tabs[0].leaf_count()), (1, 2));

        // Structural change plus window close request: written before exiting.
        app.new_tab();
        let _ = app.update(Message::CloseRequested);
        let saved = session_state::load(&file).unwrap();
        assert_eq!((saved.tabs.len(), saved.active), (2, 1));

        // Closing the last pane afterwards keeps the previous snapshot.
        let (mut app, _task) = App::with_state(sh(), Some(file.clone()), true);
        assert_eq!(app.w.tabs.len(), 2);
        let _ = app.close_tab(1);
        let _ = app.close_tab(0);
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Host launches in `app` start `sh -c script` instead of ssh/tsh (after the
    /// usual validation), so the tests never reach the network.
    fn launch_script(app: &mut App, script: &str) {
        app.launch_program = Some(Shell::new(
            crate::test_env::sh(),
            vec!["-c".to_owned(), script.to_owned()],
        ));
    }

    fn test_host(name: &str) -> hosts::Host {
        hosts::Host {
            name: name.to_owned(),
            user: None,
            source: hosts::SourceId::History,
            connect: hosts::Connect::Ssh,
        }
    }

    /// Opens one host beside the focused pane (it gets the focus); returns its id.
    fn open_host(app: &mut App, name: &str) -> PaneId {
        let _ = app.open_hosts(
            String::new(),
            vec![test_host(name)],
            Some("admin".to_owned()),
        );
        app.focused().id
    }

    fn status_of(app: &App, id: PaneId) -> connection::Status {
        app.pane_by_id(id).expect("pane exists").status
    }

    /// Waits until the process of pane `id` has ended, then delivers the exit
    /// event as the event stream would (`ChildExit` with the code).
    fn finish(app: &mut App, id: PaneId) {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(code) = app.pane_by_id(id).and_then(|pane| pane.session.exit()) {
                let _ = app.update(Message::Term(id, TermEvent::Exit(code)));
                return;
            }
            assert!(Instant::now() < end, "the process of pane {id} did not end");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn key(app: &mut App, named: Named) {
        let _ = app.update(press(Key::Named(named), Modifiers::empty(), None));
    }

    #[test]
    fn ended_connection_keeps_the_pane_with_its_output_and_code() {
        let mut app = app();
        launch_script(&mut app, "echo bye-$((6*7)); exit 3");
        let id = open_host(&mut app, "web01");
        assert_eq!(app.tab().panes.len(), 2);
        let launch = app.focused().launch.clone().expect("launch is set");
        assert_eq!(
            launch,
            connection::Launch {
                host: "web01".into(),
                user: Some("admin".into()),
                connect: hosts::Connect::Ssh
            }
        );
        assert_eq!(app.focused().name.as_deref(), Some("admin@web01"));
        finish(&mut app, id);
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(3) }
        );
        assert_eq!(app.tab().panes.len(), 2, "the pane stays open");
        assert!(wait_for(&app, "bye-42"), "{}", screen(&app));
        assert_eq!(
            connection::ended_text(Some(3)),
            "Connection ended (exit code 3)"
        );
        let _ = app.view();
        // The plain `Exit` that follows changes nothing.
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(3) }
        );
        // Other keys do nothing and reach no process.
        type_text(&mut app, "ls");
        key(&mut app, Named::Tab);
        assert_eq!(app.tab().panes.len(), 2);
        assert_eq!(app.focused().line.line(), "");
        // Global shortcuts still work: zoom.
        let size = app.metrics.font_size;
        ctrl(&mut app, "+", false);
        assert!(app.metrics.font_size > size);
        // Enter closes the pane through the normal path.
        enter(&mut app);
        assert_eq!(app.tab().panes.len(), 1);
        assert!(app.pane_by_id(id).is_none());
    }

    /// An app whose first pane asks for focus reports and shows what it gets.
    fn app_with_focus_reports() -> App {
        use alacritty_terminal::term::TermMode;
        let mut app = app();
        type_text(
            &mut app,
            "stty -echo -icanon; printf '\\033[?1004h'; cat -v",
        );
        enter(&mut app);
        let end = Instant::now() + Duration::from_secs(5);
        while !app
            .focused()
            .session
            .mode()
            .contains(TermMode::FOCUS_IN_OUT)
            && Instant::now() < end
        {
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(
            app.focused()
                .session
                .mode()
                .contains(TermMode::FOCUS_IN_OUT),
            "{}",
            screen(&app)
        );
        app
    }

    fn wait_for_text(app: &App, id: PaneId, needle: &str) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if app
                .pane_by_id(id)
                .unwrap()
                .session
                .visible_text()
                .contains(needle)
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        false
    }

    #[test]
    fn closing_a_pane_reports_the_focus_to_the_pane_that_gets_it() {
        let mut app = app_with_focus_reports();
        chord(&mut app, "E");
        let first = app
            .tab()
            .panes
            .iter()
            .map(|(_, pane)| pane.id)
            .find(|id| *id != app.focused().id)
            .unwrap();
        // The program of the first pane was told it lost the focus ...
        assert!(
            wait_for_text(&app, first, "^[[O"),
            "{}",
            app.pane_by_id(first).unwrap().session.visible_text()
        );
        // ... and is told it got it back when the other pane closes.
        chord(&mut app, "W");
        assert_eq!(app.focused().id, first);
        assert!(wait_for_text(&app, first, "^[[O^[[I"), "{}", screen(&app));
    }

    #[test]
    fn closing_a_tab_reports_the_focus_to_the_pane_that_becomes_visible() {
        let mut app = app_with_focus_reports();
        let first = app.focused().id;
        chord(&mut app, "T");
        assert_eq!(app.w.active, 1);
        assert!(
            wait_for_text(&app, first, "^[[O"),
            "{}",
            app.pane_by_id(first).unwrap().session.visible_text()
        );
        let shown = app.tab().id;
        let _ = app.update(Message::Title(titlebar::Event::CloseTab(shown)));
        assert_eq!((app.w.active, app.focused().id), (0, first));
        assert!(wait_for_text(&app, first, "^[[O^[[I"), "{}", screen(&app));
    }

    /// Every way the focus moves is reported, also ones without a call of their own: the
    /// window's focus, and moving the focus between panes.
    #[test]
    fn the_window_focus_and_focus_moves_are_reported() {
        let mut app = app_with_focus_reports();
        let first = app.focused().id;
        let _ = app.update(Message::WindowFocus(false));
        assert!(wait_for_text(&app, first, "^[[O"), "{}", screen(&app));
        // Nothing moves while the window is not focused: no report for the new pane yet.
        chord(&mut app, "E");
        let second = app.focused().id;
        assert_ne!(second, first);
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.focused().id, first);
        let _ = app.update(Message::WindowFocus(true));
        assert!(wait_for_text(&app, first, "^[[O^[[I"), "{}", screen(&app));
        // Within the window: the pane that is left loses it.
        alt_arrow(&mut app, Named::ArrowRight);
        assert_eq!(app.focused().id, second);
        assert!(
            wait_for_text(&app, first, "^[[O^[[I^[[O"),
            "{}",
            screen(&app)
        );
    }

    #[test]
    fn r_reconnects_in_place_and_escape_closes() {
        let mut app = app();
        launch_script(&mut app, "exit 1");
        let first = app.focused().id;
        let id = open_host(&mut app, "web-live-01");
        app.pane_mut(id).unwrap().broadcast_excluded = true;
        assert!(app.focused().live);
        finish(&mut app, id);
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(1) }
        );
        let order = tab_panes(&app, 0);
        // The new session runs until it is told to stop.
        launch_script(&mut app, "read line; exit 4");
        type_text(&mut app, "r");
        let pane = app.pane_by_id(id).unwrap();
        assert_eq!(pane.status, connection::Status::Running);
        assert_eq!(pane.session.exit(), None, "a new session runs");
        assert!(pane.live && pane.broadcast_excluded);
        assert_eq!(pane.name.as_deref(), Some("admin@web-live-01"));
        assert_eq!(tab_panes(&app, 0), order, "same id, same place");
        assert_eq!(app.focused().id, id);
        // A late exit event of the replaced session does not end the new one.
        let _ = app.update(Message::Term(id, TermEvent::Exit(Some(1))));
        assert_eq!(status_of(&app, id), connection::Status::Running);
        // Keys reach the new process again.
        enter(&mut app);
        finish(&mut app, id);
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(4) }
        );
        // The button does the same as R; Escape closes.
        let _ = app.update(Message::Connection(connection::Msg::Reconnect(id)));
        assert_eq!(status_of(&app, id), connection::Status::Running);
        app.pane_mut(id).unwrap().session.write(b"\n".as_slice());
        finish(&mut app, id);
        key(&mut app, Named::Escape);
        assert_eq!(tab_panes(&app, 0), [first]);
    }

    #[test]
    fn shells_and_launches_without_the_setting_close_on_exit() {
        let mut app = app();
        // A shell pane closes when its shell really exits.
        chord(&mut app, "E");
        let shell = app.focused().id;
        type_text(&mut app, "exit");
        enter(&mut app);
        finish(&mut app, shell);
        assert!(app.pane_by_id(shell).is_none());
        assert_eq!(app.tab().panes.len(), 1);
        // With the setting off, an ended connection closes its pane too.
        let mut settings = app.settings.clone();
        settings.hosts.keep_ended_connections = false;
        let _ = app.update(Message::settings_changed(settings));
        launch_script(&mut app, "exit 3");
        let id = open_host(&mut app, "web01");
        finish(&mut app, id);
        assert!(app.pane_by_id(id).is_none());
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn broadcast_skips_ended_panes_and_r_reconnects_only_the_focused_one() {
        let mut app = app();
        launch_script(&mut app, "read line; exit 3");
        let names = ["db1", "db2", "db3"];
        let _ = app.open_hosts(
            "db".to_owned(),
            names.iter().map(|name| test_host(name)).collect(),
            None,
        );
        assert!(app.tab().broadcasting() && app.tab().group.is_some());
        let ids = tab_panes(&app, 1);
        assert_eq!(ids.len(), 3);
        assert!(ids
            .iter()
            .all(|id| app.pane_by_id(*id).unwrap().launch.is_some()));
        // Only the first one ends.
        app.pane_by_id(ids[0])
            .unwrap()
            .session
            .write(b"\n".as_slice());
        finish(&mut app, ids[0]);
        assert_eq!(
            status_of(&app, ids[0]),
            connection::Status::Ended { code: Some(3) }
        );
        assert_eq!(app.input_targets(Origin::Typed(ids[1])), [ids[1], ids[2]]);
        assert_eq!(
            app.input_targets(Origin::InputLine(app.tab().id)),
            [ids[1], ids[2]]
        );
        // Typing in a running pane reaches the running ones only.
        let handle = app.locate(ids[1]).unwrap().1;
        app.set_focus(handle);
        type_text(&mut app, "abc");
        assert_eq!(app.pane_by_id(ids[1]).unwrap().line.line(), "abc");
        assert_eq!(app.pane_by_id(ids[2]).unwrap().line.line(), "abc");
        assert_eq!(app.pane_by_id(ids[0]).unwrap().line.line(), "");
        // A paste skips it as well.
        let _ = app.update(Message::Paste(Some("x".to_owned())));
        assert_eq!(app.pane_by_id(ids[0]).unwrap().line.line(), "");
        assert_eq!(app.pane_by_id(ids[2]).unwrap().line.line(), "abcx");
        // R in the ended pane reconnects only that pane, broadcast or not.
        let handle = app.locate(ids[0]).unwrap().1;
        app.set_focus(handle);
        type_text(&mut app, "r");
        assert_eq!(status_of(&app, ids[0]), connection::Status::Running);
        assert_eq!(
            app.pane_by_id(ids[2]).unwrap().line.line(),
            "abcx",
            "R is not fanned out"
        );
        assert!(app.pane_by_id(ids[1]).unwrap().session.exit().is_none());
        // The reconnected pane takes part in the broadcast again.
        assert_eq!(app.input_targets(Origin::Typed(ids[0])), ids);
    }

    #[test]
    fn disconnected_panes_wait_and_connect_by_group() {
        let mut app = app();
        launch_script(&mut app, "read line");
        let size = GridSize {
            columns: 40,
            lines: 10,
        };
        let launch = |host: &str| connection::Launch {
            host: host.to_owned(),
            user: None,
            connect: hosts::Connect::Tsh,
        };
        let disconnected =
            |app: &mut App, host: &str| app.spawn_disconnected(size, launch(host), None).unwrap();
        let tag = group::GroupTag {
            id: 99,
            name: "g".to_owned(),
        };
        let add_tab = |app: &mut App, panes: Vec<Pane>, group: Option<group::GroupTag>| {
            let state =
                pages::Panes::from_shape(group::grid_shape(panes).unwrap(), &|pane: &Pane| pane.id)
                    .unwrap();
            let mut tab = Tab::new(app.next_tab_id, state);
            app.next_tab_id += 1;
            tab.group = group;
            app.w.tabs.push(tab);
        };
        let a = vec![
            disconnected(&mut app, "n1"),
            disconnected(&mut app, "n2-live-x"),
        ];
        let b = vec![disconnected(&mut app, "n3")];
        let other = vec![disconnected(&mut app, "n4")];
        add_tab(&mut app, a, Some(tag.clone()));
        add_tab(&mut app, b, Some(tag));
        add_tab(&mut app, other, None);
        let ids: Vec<PaneId> = (1..=3).flat_map(|index| tab_panes(&app, index)).collect();
        for id in &ids {
            let pane = app.pane_by_id(*id).unwrap();
            assert_eq!(pane.status, connection::Status::Disconnected);
            assert!(!pane.session.has_process() && pane.launched);
        }
        let second = app.pane_by_id(ids[1]).unwrap();
        assert!(second.live && second.host.as_deref() == Some("n2-live-x"));
        assert_eq!(second.name.as_deref(), Some("n2-live-x"));
        assert_eq!(connection::disconnected_text("n1"), "Disconnected – n1");
        // Nothing is sent to them, Escape does nothing, Enter connects.
        app.select_tab(3);
        let _ = app.view();
        assert!(app.input_targets(Origin::Typed(ids[3])).is_empty());
        key(&mut app, Named::Escape);
        assert_eq!(status_of(&app, ids[3]), connection::Status::Disconnected);
        enter(&mut app);
        assert_eq!(status_of(&app, ids[3]), connection::Status::Running);
        assert!(app.pane_by_id(ids[3]).unwrap().session.has_process());
        // "Connect all" connects the whole group, in both tabs, and nothing else.
        let other_tab = vec![disconnected(&mut app, "n5")];
        add_tab(&mut app, other_tab, None);
        let lone = tab_panes(&app, 4)[0];
        let _ = app.update(Message::Connection(connection::Msg::ConnectAll(ids[0])));
        assert!(ids[..3]
            .iter()
            .all(|id| status_of(&app, *id) == connection::Status::Running));
        assert_eq!(status_of(&app, lone), connection::Status::Disconnected);
        // A launch that fails validation leaves a notice and the pane as it was.
        let bad = disconnected(&mut app, "-oProxyCommand=x");
        let bad_id = bad.id;
        add_tab(&mut app, vec![bad], None);
        let _ = app.connect_pane(bad_id);
        assert_eq!(status_of(&app, bad_id), connection::Status::Disconnected);
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("Invalid host name")),
            "{:?}",
            app.notices
        );
    }

    /// The failures recorded so far, newest first.
    fn failures_of(app: &App) -> Vec<failures::Failure> {
        app.failures.newest_first(None).cloned().collect()
    }

    #[test]
    fn a_failed_connection_is_listed_with_its_code_and_last_lines() {
        let mut app = app();
        launch_script(&mut app, "echo boom-$((6*7)); exit 255");
        let id = open_host(&mut app, "web01");
        finish(&mut app, id);
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(255) }
        );
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].pane, id);
        assert_eq!(listed[0].end, failures::End::Code(255));
        assert_eq!(listed[0].target, "admin@web01");
        assert_eq!(
            listed[0].group, None,
            "one host opens in the tab, without a group"
        );
        assert!(listed[0].at > 0);
        // The plain `Exit` comes once the last output has been read: the lines are complete.
        assert!(wait_for_text(&app, id, "boom-42"), "{}", screen(&app));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1, "the second event adds nothing");
        assert!(
            listed[0].tail.iter().any(|line| line.ends_with("boom-42")),
            "{:?}",
            listed[0].tail
        );
    }

    #[test]
    fn a_failure_keeps_a_line_the_terminal_wrapped_in_one_piece() {
        let mut app = app();
        // One line of 240 characters: wider than the test terminal, so it wraps on screen.
        launch_script(
            &mut app,
            "i=1; while [ $i -le 40 ]; do printf 'ab%03d ' $i; i=$((i+1)); done; echo; \
             echo end-$((40+2)); exit 255",
        );
        let id = open_host(&mut app, "web01");
        finish(&mut app, id);
        // A marker on its own row ("ab040" itself may be split across rows on screen).
        assert!(wait_for_text(&app, id, "end-42"), "{}", screen(&app));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1);
        let tail = &listed[0].tail;
        assert_eq!(tail.len(), 2, "{tail:?}");
        assert_eq!(tail[1], "end-42");
        let joined = &tail[0];
        assert!(joined.starts_with("ab001 ab002"), "{joined}");
        // At 80 columns the terminal breaks the line inside "ab014".
        assert!(joined.contains("ab013 ab014 ab015"), "{joined}");
        // The card keeps 200 characters of a line.
        assert!(!joined.contains("ab035"), "{joined}");
    }

    #[test]
    fn a_normal_logout_is_no_failure_but_a_signal_is() {
        let mut app = app();
        launch_script(&mut app, "exit 0");
        let id = open_host(&mut app, "web01");
        finish(&mut app, id);
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(0) }
        );
        assert!(app.failures.is_empty());
        launch_script(&mut app, "kill -9 $$");
        let killed = open_host(&mut app, "web02");
        finish(&mut app, killed);
        assert_eq!(
            status_of(&app, killed),
            connection::Status::Ended { code: None }
        );
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].pane, &listed[0].end),
            (killed, &failures::End::Signal)
        );
    }

    #[test]
    fn a_failure_stays_listed_when_its_pane_closes() {
        let mut app = app();
        let mut settings = app.settings.clone();
        settings.hosts.keep_ended_connections = false;
        let _ = app.update(Message::settings_changed(settings));
        launch_script(&mut app, "exit 3");
        let id = open_host(&mut app, "web01");
        finish(&mut app, id);
        assert!(app.pane_by_id(id).is_none(), "the pane closed");
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].pane, &listed[0].end),
            (id, &failures::End::Code(3))
        );
    }

    #[test]
    fn a_connection_that_cannot_start_is_listed_with_its_group() {
        let mut app = app();
        let size = GridSize {
            columns: 40,
            lines: 10,
        };
        let launch = connection::Launch {
            host: "-oProxyCommand=x".to_owned(),
            user: None,
            connect: hosts::Connect::Ssh,
        };
        let pane = app.spawn_disconnected(size, launch, None).unwrap();
        let id = pane.id;
        let state =
            pages::Panes::from_shape(group::grid_shape(vec![pane]).unwrap(), &|pane: &Pane| {
                pane.id
            })
            .unwrap();
        let mut tab = Tab::new(app.next_tab_id, state);
        app.next_tab_id += 1;
        tab.group = Some(group::GroupTag {
            id: 42,
            name: "dns".to_owned(),
        });
        app.w.tabs.push(tab);
        let _ = app.connect_pane(id);
        assert_eq!(status_of(&app, id), connection::Status::Disconnected);
        let listed = failures_of(&app);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].group, Some((42, "dns".to_owned())));
        assert!(listed[0].tail.is_empty());
        let failures::End::NotStarted(error) = &listed[0].end else {
            panic!("{:?}", listed[0].end);
        };
        assert!(error.contains("Invalid host name"), "{error}");
        assert_eq!(app.failures.newest_first(Some(42)).count(), 1);
        assert_eq!(app.failures.newest_first(Some(7)).count(), 0);
    }

    // ---- Maximised pane and moving panes by their name ----

    /// A tab with `n` panes (each split beside the focused one); the last one is focused.
    fn app_with_panes(n: usize) -> App {
        let mut app = app();
        for _ in 1..n {
            let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
        }
        assert_eq!(app.tab().panes.len(), n);
        app
    }

    fn drag_to(app: &mut App, name_of: PaneId, onto: PaneId, zone: panelayout::Zone) {
        let _ = app.update(Message::PaneDragPress(name_of));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(100.0, 100.0)));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(300.0, 100.0)));
        let _ = app.update(Message::PaneDrop(panedrag::Msg::Hover(onto, Some(zone))));
        let _ = app.update(Message::PaneDragRelease);
    }

    fn argv_text(argv: &[std::ffi::OsString]) -> Vec<String> {
        argv.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn desktop_notifications_are_off_by_default() {
        let mut app = quiet_app();
        let recorder = notify::tests::Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        assert!(!app.settings.notifications.desktop);
        let first = app.focused().id;
        app.new_tab();
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: notify::tests::finished("make", Some(3), Some(42)),
        });
        assert!(recorder.sent().is_empty(), "nothing reaches the desktop");
        assert_eq!(app.w.tabs[0].finished, Some(notify::TabMark::Failure));
    }

    #[test]
    fn long_commands_in_a_background_tab_notify_and_mark_the_tab() {
        let mut app = quiet_app();
        app.settings.notifications.desktop = true;
        let recorder = notify::tests::Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        let first = app.focused().id;
        let ended = |command: &str, code: i32, secs: u64| {
            notify::tests::finished(command, Some(code), Some(secs))
        };

        // Seen: the pane is shown and the window has the focus. Nothing happens.
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("make", 0, 42),
        });
        assert!(recorder.sent().is_empty());
        assert_eq!(app.w.tabs[0].finished, None);

        // Another tab comes to the front; the command in the first one fails.
        app.new_tab();
        assert_eq!(app.w.active, 1);
        let second = app.focused().id;
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("make -j8 --token=hunter2", 3, 42),
        });
        let sent = recorder.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            argv_text(&sent[0]),
            [
                "--app-name=Patina",
                "--urgency=normal",
                "--icon=utilities-terminal",
                "--",
                "Command failed (exit 3)",
                "make · 42.0 s"
            ]
        );
        assert_eq!(app.w.tabs[0].finished, Some(notify::TabMark::Failure));
        assert_eq!(app.w.tabs[1].finished, None);
        let _ = app.view();

        // A short command marks nothing and says nothing.
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("ls", 0, 2),
        });
        assert_eq!(recorder.sent().len(), 1);

        // A success does not hide the failure; showing the tab clears the mark.
        app.notify_rate = notify::RateState::default();
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("true", 0, 99),
        });
        assert_eq!(app.w.tabs[0].finished, Some(notify::TabMark::Failure));
        app.select_tab(0);
        assert_eq!(app.w.tabs[0].finished, None);
        let _ = app.view();

        // The window in the background: the shown pane notifies too, without a tab mark.
        app.notify_rate = notify::RateState::default();
        let _ = app.update(Message::WindowFocus(false));
        let before = recorder.sent().len();
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("sleep 60", 0, 60),
        });
        assert_eq!(recorder.sent().len(), before + 1);
        assert_eq!(app.w.tabs[0].finished, None, "the shown tab is not marked");
        assert_eq!(
            argv_text(recorder.sent().last().unwrap())[4],
            "Command finished"
        );
        let _ = app.update(Message::CommandFinished {
            pane: second,
            info: ended("sleep 60", 0, 60),
        });
        assert_eq!(recorder.sent().len(), before + 2);
        assert_eq!(app.w.tabs[1].finished, Some(notify::TabMark::Success));

        // Unknown panes and a switched-off setting are ignored.
        let _ = app.update(Message::CommandFinished {
            pane: 98_765,
            info: ended("x", 1, 99),
        });
        app.notify_rate = notify::RateState::default();
        app.settings.notifications.enabled = false;
        let count = recorder.sent().len();
        let _ = app.update(Message::CommandFinished {
            pane: first,
            info: ended("x", 1, 99),
        });
        assert_eq!(recorder.sent().len(), count);
    }

    #[test]
    fn a_pane_hidden_by_a_maximised_one_notifies() {
        let mut app = quiet_app();
        app.settings.notifications.desktop = true;
        let recorder = notify::tests::Recorder::default();
        app.notifier = Arc::new(recorder.clone());
        let hidden = app.focused().id;
        chord(&mut app, "E");
        let shown = app.focused().id;
        assert_ne!(hidden, shown);
        chord(&mut app, "X");
        assert!(app.tab().panes.maximized().is_some());
        let info = notify::tests::finished("backup", Some(0), Some(120));
        let _ = app.update(Message::CommandFinished {
            pane: shown,
            info: info.clone(),
        });
        assert!(recorder.sent().is_empty(), "the maximised pane is seen");
        let _ = app.update(Message::CommandFinished { pane: hidden, info });
        let sent = recorder.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(argv_text(&sent[0])[5], "backup · 2 m 00 s");
        assert_eq!(
            app.tab().finished,
            None,
            "no tab mark for a pane of the shown tab"
        );
    }

    #[test]
    fn maximise_shortcut_toggles_the_focused_pane() {
        let mut app = app_with_panes(3);
        let focus = app.tab().focus();
        let before = tab_panes(&app, 0);
        chord(&mut app, "X");
        assert_eq!(app.tab().panes.maximized(), Some(focus));
        assert!(app.focused().has_strip(true));
        // Layout, focus and the sessions are untouched.
        assert_eq!(tab_panes(&app, 0), before);
        assert_eq!(app.tab().focus(), focus);
        assert_eq!(app.tab().panes.len(), 3);
        let _ = app.view();
        chord(&mut app, "X");
        assert_eq!(app.tab().panes.maximized(), None);
        assert_eq!(tab_panes(&app, 0), before);
        let _ = app.view();
    }

    #[test]
    fn a_lone_pane_is_not_maximised() {
        let mut app = app();
        chord(&mut app, "X");
        assert_eq!(app.tab().panes.maximized(), None);
        assert!(app.w.pane_drag.is_none());
    }

    #[test]
    fn closing_or_splitting_while_maximised_restores_the_layout() {
        let mut app = app_with_panes(3);
        chord(&mut app, "X");
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBelow)));
        assert_eq!(
            app.tab().panes.maximized(),
            None,
            "a new pane is never hidden"
        );
        assert_eq!(app.tab().panes.len(), 4);

        chord(&mut app, "X");
        assert!(app.tab().panes.maximized().is_some());
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::ClosePane)));
        assert_eq!(app.tab().panes.maximized(), None);
        assert_eq!(app.tab().panes.len(), 3);
    }

    #[test]
    fn moving_the_focus_from_a_maximised_pane_shows_all_panes_again() {
        let mut app = app_with_panes(2);
        chord(&mut app, "X");
        let right = app.tab().focus();
        alt_arrow(&mut app, Named::ArrowLeft);
        assert_eq!(app.tab().panes.maximized(), None);
        assert_ne!(app.tab().focus(), right);
        // Nowhere to go: stays maximised.
        chord(&mut app, "X");
        alt_arrow(&mut app, Named::ArrowLeft);
        assert!(app.tab().panes.maximized().is_some());
    }

    #[test]
    fn a_pane_closed_behind_a_maximised_one_leaves_it_until_one_is_left() {
        let mut app = app_with_panes(3);
        chord(&mut app, "X");
        let shown = app.tab().focus();
        let hidden: Vec<PaneId> = app
            .tab()
            .panes
            .iter()
            .map(|(h, _)| h)
            .filter(|h| *h != shown)
            .collect();
        let _ = app.close_pane(hidden[0]);
        assert_eq!(app.tab().panes.maximized(), Some(shown));
        let _ = app.close_pane(hidden[1]);
        assert_eq!(app.tab().panes.len(), 1);
        assert_eq!(
            app.tab().panes.maximized(),
            None,
            "a lone pane is not maximised"
        );
    }

    #[test]
    fn maximise_belongs_to_the_tab_and_survives_a_tab_switch() {
        let mut app = app_with_panes(2);
        chord(&mut app, "X");
        chord(&mut app, "T");
        assert_eq!(app.w.tabs[1].panes.maximized(), None);
        named_key(&mut app, Named::PageUp, Modifiers::CTRL);
        assert_eq!(app.w.active, 0);
        assert!(app.tab().panes.maximized().is_some());
    }

    #[test]
    fn hidden_panes_keep_their_size_and_stay_in_the_broadcast() {
        let mut app = app_with_panes(2);
        let sizes: Vec<_> = app
            .tab()
            .panes
            .iter()
            .map(|(_, p)| (p.session.window_size().num_cols, p.area))
            .collect();
        toggle_broadcast(&mut app);
        chord(&mut app, "X");
        let _ = app.view();
        let after: Vec<_> = app
            .tab()
            .panes
            .iter()
            .map(|(_, p)| (p.session.window_size().num_cols, p.area))
            .collect();
        // Nothing is resized for the hidden pane; the maximised one waits for its canvas to report.
        let hidden = app
            .tab()
            .panes
            .iter()
            .position(|(h, _)| h != app.tab().focus())
            .unwrap();
        assert_eq!(sizes[hidden].0, after[hidden].0);
        // Broadcast still goes to every pane of the tab, hidden or not.
        assert_eq!(app.input_targets(Origin::InputLine(app.tab().id)).len(), 2);
        assert!(app.tab().broadcasting());
    }

    #[test]
    fn maximising_does_not_change_what_is_saved() {
        let mut app = app_with_panes(3);
        let full = app.snapshot();
        chord(&mut app, "X");
        let hidden = app.snapshot();
        assert_eq!(
            serde_json::to_string(&full).unwrap(),
            serde_json::to_string(&hidden).unwrap()
        );
        // A restored session shows the normal layout.
        let restored = serde_json::to_string(&hidden).unwrap();
        assert!(!restored.contains("maxim"), "{restored}");
    }

    #[test]
    fn maximise_is_offered_with_several_panes_only() {
        let mut app = app();
        let offered = |app: &App| {
            palette_entries::build(&app.palette_snapshot())
                .iter()
                .any(|e| e.command == palette_entries::Command::Action(Action::MaximizePane))
        };
        assert!(!offered(&app));
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
        assert!(offered(&app));
        chord(&mut app, "X");
        assert!(offered(&app));
    }

    #[test]
    fn a_pane_dragged_by_its_name_swaps_or_moves() {
        let mut app = app_with_panes(3);
        let ids = tab_panes(&app, 0);
        let focus = app.tab().focus();
        // Centre: swap the first and the last.
        drag_to(&mut app, ids[0], ids[2], panelayout::Zone::Center);
        let now = tab_panes(&app, 0);
        assert_eq!(now, vec![ids[2], ids[1], ids[0]]);
        assert!(app.w.pane_drag.is_none());
        // The dragged pane has the focus; the sessions are the same ones.
        assert_eq!(app.focused().id, ids[0]);
        let _ = focus;
        // Edge: the first goes below the last one.
        drag_to(
            &mut app,
            now[0],
            now[2],
            panelayout::Zone::Edge(panelayout::Side::Bottom),
        );
        let moved = tab_panes(&app, 0);
        assert_eq!(moved.len(), 3);
        let mut sorted = moved.clone();
        sorted.sort_unstable();
        let mut expected = ids.clone();
        expected.sort_unstable();
        assert_eq!(sorted, expected, "every pane exactly once");
        assert!(
            app.tab().panes.iter().all(|(_, p)| p.session.has_process()),
            "no process was restarted"
        );
        let _ = app.view();
    }

    #[test]
    fn a_click_on_the_name_only_focuses() {
        let mut app = app_with_panes(2);
        let ids = tab_panes(&app, 0);
        let before = tab_panes(&app, 0);
        let _ = app.update(Message::PaneDragPress(ids[0]));
        assert_eq!(app.focused().id, ids[0]);
        assert!(app.w.pane_drag.is_some());
        // A tiny movement stays a click.
        let _ = app.update(Message::PaneDragMove(iced::Point::new(10.0, 10.0)));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(12.0, 11.0)));
        let _ = app.update(Message::PaneDragRelease);
        assert!(app.w.pane_drag.is_none());
        assert_eq!(tab_panes(&app, 0), before);
    }

    #[test]
    fn escape_and_drops_outside_cancel_a_drag() {
        let mut app = app_with_panes(2);
        let ids = tab_panes(&app, 0);
        let _ = app.update(Message::PaneDragPress(ids[0]));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(0.0, 0.0)));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(200.0, 0.0)));
        let _ = app.update(Message::PaneDrop(panedrag::Msg::Hover(
            ids[1],
            Some(panelayout::Zone::Center),
        )));
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.pane_drag.is_none());
        let _ = app.update(Message::PaneDragRelease);
        assert_eq!(tab_panes(&app, 0), ids);
        // On itself, or on nothing: no change.
        drag_to(&mut app, ids[0], ids[0], panelayout::Zone::Center);
        assert_eq!(tab_panes(&app, 0), ids);
        let _ = app.update(Message::PaneDragPress(ids[0]));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(0.0, 0.0)));
        let _ = app.update(Message::PaneDragMove(iced::Point::new(200.0, 0.0)));
        let _ = app.update(Message::PaneDragRelease);
        assert_eq!(tab_panes(&app, 0), ids);
    }

    #[test]
    fn no_drag_while_maximised_or_after_a_tab_switch_or_alone() {
        let mut app = app();
        let only = app.focused().id;
        let _ = app.update(Message::PaneDragPress(only));
        assert!(app.w.pane_drag.is_none(), "a lone pane has nowhere to go");

        let mut app = app_with_panes(2);
        let ids = tab_panes(&app, 0);
        chord(&mut app, "X");
        let _ = app.update(Message::PaneDragPress(ids[0]));
        assert!(app.w.pane_drag.is_none());
        chord(&mut app, "X");

        let _ = app.update(Message::PaneDragPress(ids[0]));
        assert!(app.w.pane_drag.is_some());
        chord(&mut app, "T");
        assert!(app.w.pane_drag.is_none(), "another tab ends the drag");
    }

    #[test]
    fn a_dragged_pane_that_closes_ends_the_drag() {
        let mut app = app_with_panes(2);
        let ids = tab_panes(&app, 0);
        let _ = app.update(Message::PaneDragPress(ids[0]));
        let handle = app.locate(ids[0]).unwrap().1;
        let _ = app.close_pane(handle);
        let _ = app.update(Message::PaneDragRelease);
        assert!(app.w.pane_drag.is_none());
        assert_eq!(app.tab().panes.len(), 1);
    }

    #[test]
    fn maximised_and_drag_views_build_in_every_scheme() {
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            let mut app = app_with_panes(3);
            let ids = tab_panes(&app, 0);
            let _ = app.update(Message::PaneDragPress(ids[0]));
            let _ = app.update(Message::PaneDragMove(iced::Point::new(0.0, 0.0)));
            let _ = app.update(Message::PaneDragMove(iced::Point::new(50.0, 0.0)));
            assert!(app.w.pane_drag.is_some_and(|d| d.is_active()));
            let _ = app.view();
            let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
            chord(&mut app, "X");
            let _ = app.view();
            // With a broadcast pill, a live mark and a name next to the maximised pill.
            toggle_broadcast(&mut app);
            app.focused_mut().live = true;
            app.focused_mut().name = Some("web".into());
            let _ = app.view();
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    // ---- Keyboard operation of the dialogs and overlays ----

    fn settings_app() -> App {
        let mut app = app();
        app.settings_window = Some(app.w.key);
        app.settings_dialog = Some(settings_ui::State::with_hosts(
            settings_hosts::State::with_paths(None, None),
        ));
        rebuild_settings(&app);
        app
    }

    /// The views build lazily inside `responsive`; the tests build the panel by hand so the
    /// controls register for the keyboard focus, like a frame of the running app does.
    fn rebuild_settings(app: &App) {
        focus::set_window(app.w.key.0);
        if let Some(dialog) = &app.settings_dialog {
            dialog.rebuild(&app.settings, &app.keymap);
        }
    }

    fn dialog_key(app: &mut App, key: Named, modifiers: Modifiers) {
        named_key(app, key, modifiers);
        rebuild_settings(app);
    }

    fn select_page(app: &mut App, category: settings_ui::Category) {
        let _ = app.update(Message::Settings(settings_ui::Message::Select(category)));
        rebuild_settings(app);
    }

    fn ring_index(app: &App) -> Option<usize> {
        app.settings_dialog
            .as_ref()
            .and_then(|dialog| dialog.focus.current())
    }

    fn focus_slot(app: &mut App, index: usize) {
        let slots = focus::slots(focus::Scope::Settings);
        app.settings_dialog
            .as_mut()
            .unwrap()
            .focus
            .set(index, &slots);
        rebuild_settings(app);
    }

    #[test]
    fn enter_and_space_flip_exactly_the_switch_with_the_focus() {
        use settings_ui::{Category, Change};
        let mut flipped = 0;
        for category in [Category::General, Category::Terminal, Category::Hosts] {
            let mut app = settings_app();
            // With the "Advanced" blocks open: their switches too.
            app.settings_dialog.as_mut().unwrap().advanced = Category::ALL.into_iter().collect();
            select_page(&mut app, category);
            let count = focus::slots(focus::Scope::Settings).len();
            for index in app.settings_dialog.as_ref().unwrap().sidebar_stops()..count {
                let Some(message) =
                    focus::press::<settings_ui::Message>(focus::Scope::Settings, index)
                else {
                    continue;
                };
                // What the switch must do to the settings.
                let expected: Box<dyn Fn(&config::Settings) -> config::Settings> = match message {
                    settings_ui::Message::Item(settings_app::items::Msg::Set(
                        key,
                        patina_settings::Value::Bool(on),
                    )) => Box::new(move |before| {
                        settings_app::apply(before, [(key, &patina_settings::Value::Bool(on))])
                    }),
                    settings_ui::Message::Set(change) => {
                        if !matches!(
                            change,
                            Change::HostsSshConfig(_)
                                | Change::HostsLists(_)
                                | Change::HostsHistory(_)
                                | Change::HostsTeleport(_)
                                | Change::HostsKeepEnded(_)
                                | Change::BroadcastGroupsDefault(_)
                        ) {
                            continue;
                        }
                        Box::new(move |before| change.clone().applied_to(before))
                    }
                    _ => continue,
                };
                for key in [Named::Space, Named::Enter] {
                    let before = app.settings.clone();
                    focus_slot(&mut app, index);
                    dialog_key(&mut app, key, Modifiers::empty());
                    assert_eq!(
                        app.settings,
                        expected(&before),
                        "{category:?} slot {index} {key:?}"
                    );
                    assert_ne!(app.settings, before);
                    // The same key flips it back; nothing else changed on the way.
                    dialog_key(&mut app, key, Modifiers::empty());
                    assert_eq!(app.settings, before, "{category:?} slot {index} {key:?}");
                }
                flipped += 1;
            }
        }
        assert_eq!(
            flipped, 31,
            "every switch of the General, Terminal and Hosts pages"
        );
    }

    /// The id of the first text field of the page that is shown (after the search field).
    fn first_text_field(app: &App) -> iced::widget::Id {
        let slots = focus::slots(focus::Scope::Settings);
        slots
            .iter()
            .skip(app.settings_dialog.as_ref().unwrap().sidebar_stops())
            .find_map(|slot| slot.text.clone())
            .expect("the page has a text field")
    }

    #[test]
    fn keys_in_a_clicked_text_field_never_operate_the_dialog_behind_it() {
        use settings_ui::Category;
        for category in [Category::Appearance, Category::Terminal, Category::Hosts] {
            let mut app = settings_app();
            select_page(&mut app, category);
            let before = app.settings.clone();
            // The user clicked into a field: the application learns of it as the click's follow-up.
            let id = first_text_field(&app);
            let _ = app.update(Message::Settings(settings_ui::Message::FieldFocused(id)));
            rebuild_settings(&app);
            assert!(app.settings_dialog.as_ref().unwrap().focus.in_text());
            for key in [Named::Enter, Named::ArrowUp, Named::ArrowDown, Named::Space] {
                dialog_key(&mut app, key, Modifiers::empty());
                assert_eq!(
                    app.settings_dialog.as_ref().map(|dialog| dialog.category),
                    Some(category),
                    "{category:?} {key:?}"
                );
                assert_eq!(app.settings, before, "{category:?} {key:?}");
            }
            // Enter in the field itself is the field's: it is not left over for the dialog.
            let _ = app.update(Message::Settings(settings_ui::Message::FieldSubmitted));
            assert_eq!(app.settings, before);
        }
    }

    #[test]
    fn selecting_the_page_that_is_shown_keeps_its_unsaved_state() {
        use settings_ui::Category;
        let mut app = settings_app();
        snip(&mut app, "One", "echo one", false);
        snip(&mut app, "Two", "echo two", false);
        select_page(&mut app, Category::Snippets);
        let _ = app.update(Message::Settings(settings_ui::Message::Snippets(
            settings_snippets::Msg::Select(1),
        )));
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().snippets.selected,
            Some(1)
        );
        select_page(&mut app, Category::Snippets);
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().snippets.selected,
            Some(1),
            "not reset to the first entry"
        );
        // An editor that is open on the hosts page stays open.
        select_page(&mut app, Category::Hosts);
        let _ = app.update(Message::Settings(settings_ui::Message::Hosts(
            settings_hosts::Msg::NewList,
        )));
        let _ = app.update(Message::Settings(settings_ui::Message::Hosts(
            settings_hosts::Msg::EditorName("Draft".into()),
        )));
        select_page(&mut app, Category::Hosts);
        let editor = app
            .settings_dialog
            .as_ref()
            .unwrap()
            .hosts
            .editor
            .as_ref()
            .expect("the editor is still open");
        assert_eq!(editor.name, "Draft");
        // Another page and back is a new start, as before.
        select_page(&mut app, Category::General);
        select_page(&mut app, Category::Hosts);
        assert!(app.settings_dialog.as_ref().unwrap().hosts.editor.is_none());
    }

    #[test]
    fn a_pending_settings_edit_is_saved_when_the_window_closes() {
        let dir = temp_dir("quit-flush");
        let mut app = app_with_config(&dir);
        app.settings_window = Some(app.w.key);
        app.settings_dialog = Some(settings_ui::State::with_hosts(
            settings_hosts::State::with_paths(None, None),
        ));
        select_page(&mut app, settings_ui::Category::Hosts);
        let _ = app.update(Message::Settings(settings_ui::Message::Hosts(
            settings_hosts::Msg::PatternInput("flushed-*".into()),
        )));
        let file = dir.join("patina").join("settings.toml");
        assert!(!file.exists(), "the edit waits for its pause");
        let _ = app.update(Message::CloseRequested);
        let saved = std::fs::read_to_string(&file).expect("written at quit");
        assert!(saved.contains("flushed-*"), "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_asks_with_the_ring_on_cancel_and_a_held_key_confirms_nothing() {
        use settings_ui::Category;
        let mut app = settings_app();
        select_page(&mut app, Category::Profiles);
        let _ = app.update(Message::Settings(settings_ui::Message::Profiles(
            settings_profiles::Msg::Add,
        )));
        rebuild_settings(&app);
        let count = app.settings.profiles.list.len();
        assert!(count > 0);
        let delete = (0..focus::slots(focus::Scope::Settings).len())
            .find(|&i| {
                focus::press::<settings_ui::Message>(focus::Scope::Settings, i)
                    == Some(settings_ui::Message::Profiles(
                        settings_profiles::Msg::Delete,
                    ))
            })
            .expect("a Delete button");
        focus_slot(&mut app, delete);
        dialog_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(
            app.settings_dialog
                .as_ref()
                .unwrap()
                .profiles
                .confirm_delete
        );
        // The ring is where the confirmation's first button is: Cancel.
        assert_eq!(
            focus::press::<settings_ui::Message>(focus::Scope::Settings, ring_index(&app).unwrap()),
            Some(settings_ui::Message::Profiles(
                settings_profiles::Msg::DeleteCancel
            ))
        );
        // A repeat of the key does not press anything at all.
        let held = Message::Key(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Enter),
            modified_key: Key::Named(Named::Enter),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: true,
        });
        let _ = app.update(held);
        assert!(
            app.settings_dialog
                .as_ref()
                .unwrap()
                .profiles
                .confirm_delete
        );
        // Enter itself cancels; the profile is still there.
        dialog_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(
            !app.settings_dialog
                .as_ref()
                .unwrap()
                .profiles
                .confirm_delete
        );
        assert_eq!(app.settings.profiles.list.len(), count);
    }

    #[test]
    fn a_held_enter_does_not_flip_a_switch_again() {
        let mut app = settings_app();
        let slots = focus::slots(focus::Scope::Settings);
        let switch = (0..slots.len())
            .find(|&i| {
                matches!(
                    focus::press::<settings_ui::Message>(focus::Scope::Settings, i),
                    Some(settings_ui::Message::Item(settings_app::items::Msg::Set(
                        "general.check_updates",
                        _
                    )))
                )
            })
            .unwrap();
        focus_slot(&mut app, switch);
        let before = app.settings.general.check_updates;
        let held = |repeat| {
            Message::Key(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Enter),
                modified_key: Key::Named(Named::Enter),
                physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat,
            })
        };
        let _ = app.update(held(true));
        assert_eq!(app.settings.general.check_updates, before);
        let _ = app.update(held(false));
        assert_ne!(app.settings.general.check_updates, before);
    }

    /// The settings dialog on the Appearance page with the ring in the interface size field.
    fn app_in_the_ui_scale_field() -> App {
        let mut app = settings_app();
        select_page(&mut app, settings_ui::Category::Appearance);
        let field = focus::slots(focus::Scope::Settings)
            .iter()
            .position(|slot| slot.text == Some(settings_ui::UI_SCALE_FIELD.into()))
            .expect("the field has a slot");
        focus_slot(&mut app, field);
        app
    }

    fn type_ui_scale(app: &mut App, text: &str) {
        let _ = app.update(Message::Settings(settings_ui::Message::Item(
            settings_app::items::Msg::Input(settings_ui::UI_SCALE_FIELD, text.to_owned()),
        )));
    }

    #[test]
    fn escape_in_the_interface_size_field_gives_up_the_typed_number() {
        let mut app = app_in_the_ui_scale_field();
        type_ui_scale(&mut app, "80");
        // The field takes the Escape itself: it arrives as a captured key.
        let _ = app.update(Message::SearchKey(escape_event()));
        assert!(app.settings_dialog.is_some());
        assert!(!app
            .settings_dialog
            .as_ref()
            .unwrap()
            .items
            .text
            .contains_key(settings_ui::UI_SCALE_FIELD));
        // The next Escape closes the dialog without applying the 80 %.
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
        assert_eq!(app.settings.appearance.ui_scale, 100);
    }

    #[test]
    fn zoom_keeps_a_number_typed_into_the_interface_size_field() {
        let mut app = app_in_the_ui_scale_field();
        type_ui_scale(&mut app, "150");
        let size = app.settings.appearance.font_size;
        ctrl(&mut app, "+", false);
        assert_eq!(app.settings.appearance.font_size, size + 1.0);
        assert_eq!(
            app.settings_dialog
                .as_ref()
                .unwrap()
                .items
                .text
                .get(settings_ui::UI_SCALE_FIELD)
                .map(String::as_str),
            Some("150")
        );
        let _ = app.close_settings();
        assert_eq!(app.settings.appearance.ui_scale, 150);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn one_escape_closes_the_dialog_after_a_click_away_from_a_field() {
        let mut app = settings_app();
        select_page(&mut app, settings_ui::Category::Appearance);
        let _ = app.update(Message::Settings(settings_ui::Message::FieldFocused(
            settings_ui::UI_SCALE_FIELD.into(),
        )));
        assert!(app.settings_dialog.as_ref().unwrap().focus.in_text());
        // The click on the empty page area: no field has the focus any more.
        let _ = app.update(Message::Settings(settings_ui::Message::FieldBlurred));
        assert!(!app.settings_dialog.as_ref().unwrap().focus.in_text());
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
    }

    /// The character `key` with `modifiers`, as a first press or as a key auto-repeat.
    fn held_key(app: &mut App, key: &str, modifiers: Modifiers, repeat: bool) {
        let _ = app.update(Message::Key(keyboard::Event::KeyPressed {
            key: Key::Character(key.into()),
            modified_key: Key::Character(key.into()),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat,
        }));
    }

    #[test]
    fn a_held_shortcut_acts_once_unless_repeating_is_its_point() {
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        let mut app = app_with_panes(3);
        // A held Ctrl+Shift+W closes one pane (and never the window).
        held_key(&mut app, "W", ctrl_shift, false);
        for _ in 0..5 {
            held_key(&mut app, "W", ctrl_shift, true);
        }
        assert_eq!(app.w.tabs.len(), 1);
        assert_eq!(app.tab().panes.len(), 2);
        // A held Ctrl+Shift+X maximises once (a repeat would toggle it back).
        held_key(&mut app, "X", ctrl_shift, false);
        assert!(app.tab().panes.maximized().is_some());
        held_key(&mut app, "X", ctrl_shift, true);
        assert!(app.tab().panes.maximized().is_some());
        // A held Ctrl+Shift+T opens one tab.
        held_key(&mut app, "T", ctrl_shift, false);
        for _ in 0..5 {
            held_key(&mut app, "T", ctrl_shift, true);
        }
        assert_eq!(app.w.tabs.len(), 2);
        // Zooming is a step: the repeats go on.
        let size = app.settings.appearance.font_size;
        held_key(&mut app, "+", Modifiers::CTRL, false);
        held_key(&mut app, "+", Modifiers::CTRL, true);
        held_key(&mut app, "+", Modifiers::CTRL, true);
        assert_eq!(app.settings.appearance.font_size, size + 3.0);
    }

    #[test]
    fn dialogs_keep_the_keyboard_focus_from_the_search_bar_behind_them() {
        let mut app = app();
        chord(&mut app, "F");
        let search_id = app
            .focused()
            .search
            .as_ref()
            .expect("search bar open")
            .id
            .clone();
        assert_eq!(app.search_focus_target(), Some(search_id.clone()));
        // Resizing the window or the zoom asks for the focus again; a dialog above keeps it.
        let _ = app.open_host_dialog();
        assert_eq!(app.search_focus_target(), None);
        app.w.host_dialog = None;
        app.open_settings();
        assert_eq!(app.search_focus_target(), None);
        app.settings_dialog = None;
        assert_eq!(app.search_focus_target(), Some(search_id));
    }

    #[test]
    fn a_snippet_is_not_inserted_while_the_search_bar_or_the_name_field_is_open() {
        let mut app = app();
        snip(&mut app, "Calc", "echo sn-$((6*7))", true);
        snip(&mut app, "Ask", "echo {{x}}", true);
        chord(&mut app, "F");
        let _ = insert(&mut app, "Calc");
        let _ = insert(&mut app, "Ask");
        assert!(
            app.w.snippet_card.is_none(),
            "no card behind the search bar"
        );
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("Close the search bar")),
            "{:?}",
            app.notices
        );
        assert!(!has_output(&app, "sn-42"));
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.focused().search.is_none());
        // The name field counts too.
        chord(&mut app, "R");
        let _ = insert(&mut app, "Calc");
        assert!(!has_output(&app, "sn-42"));
        rename_msg(&mut app, RenameMsg::Cancel);
        // With both closed it goes through.
        let _ = insert(&mut app, "Calc");
        assert!(wait_for(&app, "sn-42"), "{}", screen(&app));
    }

    #[test]
    fn the_copy_entries_know_about_a_selection_without_building_its_text() {
        let mut app = app();
        assert!(!app.palette_snapshot().has_selection);
        // Something to copy, whatever the shell printed so far.
        blocks::tests::feed_session(&app.focused().session, "text\r\n");
        app.focused().session.select_all();
        assert!(app.palette_snapshot().has_selection);
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        assert!(app.w.menu.expect("menu").can_copy);
        app.w.menu = None;
        app.focused().session.clear_selection();
        assert!(!app.palette_snapshot().has_selection);
    }

    #[test]
    fn tab_and_arrows_operate_the_pages_of_the_open_dialog() {
        use settings_ui::Category;
        let mut app = settings_app();
        // Down in the category list shows the next page and keeps the ring there (the search
        // field comes before the list).
        dialog_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(
            app.settings_dialog.as_ref().map(|d| d.category),
            Some(Category::Layouts)
        );
        assert_eq!(ring_index(&app), Some(2));
        dialog_key(&mut app, Named::ArrowUp, Modifiers::empty());
        assert_eq!(
            app.settings_dialog.as_ref().map(|d| d.category),
            Some(Category::General)
        );
        // Tab leaves the list for the first control of the page: the language segment that is
        // chosen.
        dialog_key(&mut app, Named::Tab, Modifiers::empty());
        let first = ring_index(&app).unwrap();
        assert!(first >= app.settings_dialog.as_ref().unwrap().sidebar_stops());
        assert_eq!(app.settings.general.language, config::LanguageSetting::Auto);
        // Right chooses the next segment and applies it at once; Left chooses back.
        dialog_key(&mut app, Named::ArrowRight, Modifiers::empty());
        assert_eq!(
            app.settings.general.language,
            config::LanguageSetting::English
        );
        assert_eq!(ring_index(&app), Some(first + 1));
        dialog_key(&mut app, Named::ArrowLeft, Modifiers::empty());
        assert_eq!(app.settings.general.language, config::LanguageSetting::Auto);
        i18n::set_language(i18n::Lang::En);
        // Shift+Tab goes back to the navigation.
        dialog_key(&mut app, Named::Tab, Modifiers::SHIFT);
        assert_eq!(ring_index(&app), Some(1));
        // A stepper: Right and Up make more, Left and Down less.
        select_page(&mut app, Category::Terminal);
        let slots = focus::slots(focus::Scope::Settings);
        let stepper = slots
            .iter()
            .position(|slot| slot.kind == focus::Kind::Adjust)
            .unwrap();
        focus_slot(&mut app, stepper);
        let lines = app.settings.terminal.scrollback_lines;
        dialog_key(&mut app, Named::ArrowRight, Modifiers::empty());
        assert_eq!(app.settings.terminal.scrollback_lines, lines + 1000);
        dialog_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(app.settings.terminal.scrollback_lines, lines);
        // A segmented control of another page: the cursor shape, in the order Block, Beam, Underline.
        let shape = (0..slots.len())
            .find(|&i| {
                matches!(
                    focus::press::<settings_ui::Message>(focus::Scope::Settings, i),
                    Some(settings_ui::Message::Item(settings_app::items::Msg::Set(
                        "terminal.cursor_shape",
                        _
                    )))
                )
            })
            .unwrap();
        focus_slot(&mut app, shape);
        dialog_key(&mut app, Named::ArrowRight, Modifiers::empty());
        assert_eq!(
            app.settings.terminal.cursor_shape,
            config::CursorShapeSetting::Beam
        );
        dialog_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(
            app.settings.terminal.cursor_shape,
            config::CursorShapeSetting::Underline
        );
    }

    #[test]
    fn the_close_button_closes_the_dialog_from_the_keyboard() {
        let mut app = settings_app();
        dialog_key(&mut app, Named::Tab, Modifiers::SHIFT);
        assert_eq!(
            ring_index(&app),
            Some(settings_ui::SEARCH_STOP),
            "Shift+Tab from the start reaches the search field"
        );
        dialog_key(&mut app, Named::Tab, Modifiers::SHIFT);
        assert_eq!(
            ring_index(&app),
            Some(focus::slots(focus::Scope::Settings).len() - 1),
            "then the close button"
        );
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.settings_dialog.is_none());
    }

    #[test]
    fn ctrl_f_focuses_the_settings_search_and_escape_empties_it_first() {
        let mut app = settings_app();
        ctrl(&mut app, "f", false);
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert_eq!(dialog.focus.current(), Some(settings_ui::SEARCH_STOP));
        assert!(dialog.focus.in_text());
        let _ = app.update(Message::Settings(settings_ui::Message::SearchInput(
            "log".into(),
        )));
        rebuild_settings(&app);
        // The first Escape empties the field, the next leaves it, the last closes the dialog.
        escape(&mut app);
        let dialog = app.settings_dialog.as_ref().expect("still open");
        assert!(dialog.search.is_empty());
        assert!(dialog.focus.in_text(), "still in the field");
        escape(&mut app);
        assert!(!app.settings_dialog.as_ref().unwrap().focus.in_text());
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
        // The field took the Escape itself (a captured key): the same order.
        let mut app = settings_app();
        ctrl(&mut app, "f", false);
        let _ = app.update(Message::Settings(settings_ui::Message::SearchInput(
            "log".into(),
        )));
        let _ = app.update(Message::SearchKey(escape_event()));
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert!(dialog.search.is_empty() && dialog.focus.in_text());
    }

    #[test]
    fn a_slash_focuses_the_settings_search_but_types_in_a_text_field() {
        let mut app = settings_app();
        let slash = |app: &mut App| {
            let _ = app.update(press(
                Key::Character("/".into()),
                Modifiers::empty(),
                Some("/"),
            ));
        };
        slash(&mut app);
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert_eq!(dialog.focus.current(), Some(settings_ui::SEARCH_STOP));
        assert!(dialog.focus.in_text());
        // In the field the key is text: it must not jump anywhere (nothing to do, still there).
        slash(&mut app);
        let dialog = app.settings_dialog.as_ref().unwrap();
        assert_eq!(dialog.focus.current(), Some(settings_ui::SEARCH_STOP));
    }

    #[test]
    fn escape_ends_an_inline_edit_before_it_closes_the_dialog() {
        use settings_ui::Category;
        // A text field the focus moved into: the first Escape leaves it, the second closes.
        let mut app = settings_app();
        select_page(&mut app, Category::Appearance);
        let slots = focus::slots(focus::Scope::Settings);
        let text = slots
            .iter()
            .position(|slot| slot.kind == focus::Kind::Text)
            .unwrap();
        focus_slot(&mut app, text);
        assert!(app.settings_dialog.as_ref().unwrap().focus.in_text());
        escape(&mut app);
        assert!(
            app.settings_dialog.is_some(),
            "the first Escape only leaves the field"
        );
        assert!(!app.settings_dialog.as_ref().unwrap().focus.in_text());
        escape(&mut app);
        assert!(app.settings_dialog.is_none());

        // The same when the field itself took the Escape (it arrives as a captured key).
        let mut app = settings_app();
        select_page(&mut app, Category::Appearance);
        focus_slot(&mut app, text);
        let _ = app.update(Message::SearchKey(escape_event()));
        assert!(!app.settings_dialog.as_ref().unwrap().focus.in_text());
        escape(&mut app);
        assert!(
            app.settings_dialog.is_none(),
            "one Escape after the field gave up the focus"
        );

        // Capturing a shortcut: Tab and Escape belong to the capture; Escape cancels it only.
        let mut app = settings_app();
        select_page(&mut app, Category::Keys);
        let slots = focus::slots(focus::Scope::Settings);
        let row = slots
            .iter()
            .position(|slot| slot.kind == focus::Kind::List)
            .unwrap();
        focus_slot(&mut app, row);
        dialog_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(settings_keys::capturing(
            &app.settings_dialog.as_ref().unwrap().keys
        ));
        dialog_key(&mut app, Named::Tab, Modifiers::empty());
        assert!(
            settings_keys::capturing(&app.settings_dialog.as_ref().unwrap().keys),
            "Tab is no shortcut: still waiting"
        );
        assert_eq!(ring_index(&app), Some(row), "and the ring did not move");
        escape(&mut app);
        assert!(app.settings_dialog.is_some());
        assert!(
            !settings_keys::capturing(&app.settings_dialog.as_ref().unwrap().keys),
            "Escape cancels the capture"
        );
        escape(&mut app);
        assert!(app.settings_dialog.is_none());
    }

    #[test]
    fn up_and_down_walk_the_shortcut_list_and_enter_starts_a_capture() {
        let mut app = settings_app();
        select_page(&mut app, settings_ui::Category::Keys);
        let slots = focus::slots(focus::Scope::Settings);
        let rows: Vec<usize> = (0..slots.len())
            .filter(|&i| slots[i].kind == focus::Kind::List)
            .collect();
        focus_slot(&mut app, rows[0]);
        dialog_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(ring_index(&app), Some(rows[1]));
        dialog_key(&mut app, Named::ArrowUp, Modifiers::empty());
        dialog_key(&mut app, Named::ArrowUp, Modifiers::empty());
        assert_eq!(ring_index(&app), Some(*rows.last().unwrap()), "wraps");
        // The key capture works on the row with the focus: a free chord is stored.
        dialog_key(&mut app, Named::Enter, Modifiers::empty());
        let _ = app.update(press(
            Key::Character("k".into()),
            Modifiers::CTRL | Modifiers::ALT,
            None,
        ));
        assert!(!settings_keys::capturing(
            &app.settings_dialog.as_ref().unwrap().keys
        ));
        assert_eq!(app.settings.keys.len(), 1);
    }

    /// Keys typed while an overlay is open must not reach the shell behind it.
    fn nothing_reaches_the_shell(app: &mut App, close: impl Fn(&mut App)) {
        type_text(app, "echo hidden-$((6*7))");
        for named in [
            Named::Tab,
            Named::Space,
            Named::ArrowDown,
            Named::ArrowUp,
            Named::ArrowLeft,
            Named::ArrowRight,
            Named::Home,
            Named::Backspace,
        ] {
            named_key(app, named, Modifiers::empty());
        }
        named_key(app, Named::Tab, Modifiers::SHIFT);
        close(app);
        enter(app);
        assert!(wait_for(app, "$"), "{}", screen(app));
        assert!(!has_output(app, "hidden-42"), "{}", screen(app));
        assert!(!screen(app).contains("echo"), "{}", screen(app));
    }

    #[test]
    fn keys_of_the_dialogs_never_reach_the_terminal() {
        // The settings dialog on a page with text fields, switches and a stepper.
        let mut app = settings_app();
        select_page(&mut app, settings_ui::Category::Terminal);
        nothing_reaches_the_shell(&mut app, |app| {
            let _ = app.update(Message::Settings(settings_ui::Message::Close));
        });
        // The "Open hosts" dialog.
        let mut app = self::app();
        ctrl(&mut app, "l", true);
        nothing_reaches_the_shell(&mut app, escape);
        assert!(app.w.host_dialog.is_none());
    }

    #[test]
    fn host_dialog_buttons_work_from_the_keyboard() {
        let mut app = app();
        ctrl(&mut app, "l", true);
        app.w.host_dialog.as_ref().unwrap().rebuild();
        // Editor -> find -> replace with -> "Only at the end" -> the chosen user mode -> switch
        // -> Cancel (Undo, Replace, the user field, the list name and Open are off without
        // something to undo or replace, "Other user", saving and hosts).
        for expected in [1, 2, 3, 6, 11, 12] {
            named_key(&mut app, Named::Tab, Modifiers::empty());
            app.w.host_dialog.as_ref().unwrap().rebuild();
            assert_eq!(
                app.w.host_dialog.as_ref().unwrap().focus.current(),
                Some(expected)
            );
        }
        // The focus is on Cancel now; Enter cancels.
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.host_dialog.is_none());
        // Back at the terminal: keys type into the pane again.
        type_text(&mut app, "echo typed-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "typed-42"), "{}", screen(&app));
    }

    fn pending_run_for(app: &App, line: &str) -> guard::PendingRun {
        guard::PendingRun {
            origin: crate::modules::broadcast::ring::Origin::Typed(app.focused().id),
            bytes: line.as_bytes().to_vec(),
            targets: vec![app.focused().id],
            warning: guard::LiveWarning {
                line: line.trim().to_owned(),
                rule: "echo".to_owned(),
                hosts: vec!["db-live-01".to_owned()],
                uncertain: false,
                plugin: None,
                from_rule: None,
                after_rule: None,
            },
        }
    }

    fn open_run_confirmation(app: &mut App) {
        let pending = pending_run_for(app, "echo ran-$((6*7))\n");
        let _ = guard::confirm_dialog(&pending, 1.0, None);
        app.w.pending_run = Some(pending);
        app.w.confirm_focus = focus::Ring::starting_at(0);
    }

    #[test]
    fn the_live_confirmation_cancels_by_default_and_runs_only_on_the_focused_run_button() {
        // Enter without moving the focus cancels, like before.
        let mut app = app();
        open_run_confirmation(&mut app);
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!has_output(&app, "ran-42"), "{}", screen(&app));

        // Tab moves to "Run"; Space then runs it.
        let mut app = self::app();
        open_run_confirmation(&mut app);
        named_key(&mut app, Named::Tab, Modifiers::empty());
        assert_eq!(app.w.confirm_focus.shown(), Some(1));
        assert!(app.w.pending_run.is_some(), "Tab alone decides nothing");
        named_key(&mut app, Named::Space, Modifiers::empty());
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, "ran-42"), "{}", screen(&app));

        // Escape cancels, whatever has the focus.
        let mut app = self::app();
        open_run_confirmation(&mut app);
        named_key(&mut app, Named::Tab, Modifiers::empty());
        escape(&mut app);
        assert!(app.w.pending_run.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!has_output(&app, "ran-42"), "{}", screen(&app));
    }

    #[test]
    fn the_paste_confirmation_pastes_by_default_and_cancels_on_the_focused_cancel_button() {
        let open = |app: &mut App| {
            let pending = crate::modules::broadcast::ring::PendingPaste {
                source: app.focused().id,
                text: "echo pasted-$((6*7))\n".into(),
                targets: vec![app.focused().id],
                snippet: None,
                editor: false,
            };
            let _ = crate::modules::broadcast::ring::confirm_dialog(&pending, 1.0, None);
            app.w.pending_paste = Some(pending);
            app.w.confirm_focus = focus::Ring::starting_at(1);
        };
        let mut app = app();
        open(&mut app);
        enter(&mut app);
        assert!(app.w.pending_paste.is_none());
        assert!(wait_for(&app, "pasted-42"), "{}", screen(&app));

        let mut app = self::app();
        open(&mut app);
        named_key(&mut app, Named::Tab, Modifiers::empty());
        assert_eq!(app.w.confirm_focus.shown(), Some(0), "Tab wraps to Cancel");
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.pending_paste.is_none());
        std::thread::sleep(Duration::from_millis(300));
        assert!(!has_output(&app, "pasted-42"), "{}", screen(&app));
    }

    // --- Links sent by programs (OSC 8) ---

    thread_local! {
        /// The addresses the fake opener was asked to open (the real one starts a browser).
        static OPENED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn fake_opener(url: &str) -> Result<(), String> {
        OPENED.with(|opened| opened.borrow_mut().push(url.to_owned()));
        Ok(())
    }

    fn opened() -> Vec<String> {
        OPENED.with(|opened| opened.borrow().clone())
    }

    fn app_with_fake_opener() -> App {
        let mut app = app();
        app.link_opener = fake_opener;
        OPENED.with(|opened| opened.borrow_mut().clear());
        app
    }

    fn click_hyperlink(app: &mut App, text: &str, uri: &str) {
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::OpenHyperlink {
                uri: uri.to_owned(),
                text: text.to_owned(),
                word: text.to_owned(),
                cut: false,
            },
        ));
    }

    #[test]
    fn a_program_link_with_a_plain_text_opens_with_exactly_its_target() {
        let mut app = app_with_fake_opener();
        click_hyperlink(&mut app, "the docs", "https://example.com/docs?a=1&b=2");
        assert_eq!(opened(), ["https://example.com/docs?a=1&b=2"]);
        assert!(app.w.link_confirm.is_none());
        // Text and target with the same host: no question either.
        click_hyperlink(&mut app, "www.example.com", "https://example.com/x");
        assert_eq!(opened().len(), 2);
        assert!(app.w.link_confirm.is_none());
    }

    #[test]
    fn targets_that_never_open_do_nothing() {
        let mut app = app_with_fake_opener();
        for uri in [
            "file://elsewhere.example/etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
            "vbscript:x",
            "mailto:a@example.org?bcc=b@example.org",
            "relative/path",
            "",
            "https://example.com/\n--help",
        ] {
            click_hyperlink(&mut app, "text", uri);
            assert!(app.w.link_confirm.is_none(), "{uri:?}");
        }
        assert!(opened().is_empty());
    }

    #[test]
    fn mail_links_open_and_other_schemes_ask_first() {
        let mut app = app_with_fake_opener();
        click_hyperlink(
            &mut app,
            "write to us",
            "mailto:help@example.org?subject=Hi",
        );
        assert_eq!(opened(), ["mailto:help@example.org?subject=Hi"]);
        click_hyperlink(&mut app, "box", "ssh://admin@box.example");
        let pending = app.w.link_confirm.clone().expect("asks first");
        assert_eq!(pending.why, hyperlinks::Why::Scheme);
        assert_eq!(opened().len(), 1, "nothing opens before the answer");
        let _ = app.link_card_message(linkcard::Msg::Open);
        assert_eq!(opened()[1], "ssh://admin@box.example");
    }

    #[test]
    fn file_links_ask_in_local_panes_and_do_nothing_elsewhere() {
        let mut app = app_with_fake_opener();
        let uri = "file:///nonexistent-patina-test/notes.txt";
        app.open_hyperlink("notes", "notes", uri, false, false);
        assert!(app.w.link_confirm.is_none());
        app.open_hyperlink("notes", "notes", uri, false, true);
        let pending = app.w.link_confirm.clone().expect("asks first");
        assert_eq!(pending.why, hyperlinks::Why::File);
        let _ = app.link_card_message(linkcard::Msg::Cancel);
        assert!(opened().is_empty());
        app.open_hyperlink("notes", "notes", uri, false, true);
        let _ = app.link_card_message(linkcard::Msg::Open);
        // Opened on a background thread (the task), never on the thread of the interface.
        assert!(app.w.link_confirm.is_none());
        assert!(opened().is_empty());
        assert_eq!(links::open_file(uri, fake_opener), links::FileOpen::Opened);
        assert_eq!(opened(), [uri]);
        // A launcher is refused by its name, before any question.
        let launcher = "file:///nonexistent-patina-test/x.desktop";
        app.open_hyperlink("x", "x", launcher, false, true);
        assert!(app.w.link_confirm.is_none());
        assert_eq!(opened().len(), 1);
        // A raw `?` or `#` makes the link unusable: no question, nothing opens.
        for odd in [
            "file:///nonexistent-patina-test/setup?.jar",
            "file:///nonexistent-patina-test/notes.txt#x",
        ] {
            app.open_hyperlink("x", "x", odd, false, true);
            assert!(app.w.link_confirm.is_none(), "{odd}");
        }
        assert_eq!(opened().len(), 1);
    }

    #[test]
    fn a_file_link_to_a_program_asks_first_and_is_refused_after_the_answer() {
        use std::os::unix::fs::PermissionsExt;
        let mut app = app_with_fake_opener();
        let dir = crate::test_dir::TempDir::new();
        let program = dir.path().join("tool");
        std::fs::write(&program, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let uri = format!("file://{}", program.display());
        // The click does not look at the file: the question comes first.
        app.open_hyperlink("tool", "tool", &uri, false, true);
        assert_eq!(
            app.w.link_confirm.as_ref().map(|pending| pending.why),
            Some(hyperlinks::Why::File)
        );
        let _ = app.link_card_message(linkcard::Msg::Open);
        // The check after the answer (on its thread) refuses it, and says so.
        assert_eq!(
            links::open_file(&uri, fake_opener),
            links::FileOpen::Refused
        );
        let _ = app.update(Message::FileLinkOpened(links::FileOpen::Refused));
        assert!(opened().is_empty());
        assert!(app.w.toast.is_some());
    }

    #[test]
    fn a_link_whose_text_was_not_read_to_the_end_asks_first() {
        let mut app = app_with_fake_opener();
        let id = app.focused().id;
        // Cut at the edge of a very long line's piece, or longer than the text cap.
        let long = "y".repeat(5000);
        for (text, cut) in [("yyyy", true), (long.as_str(), false)] {
            let _ = app.update(Message::View(
                id,
                ViewEvent::OpenHyperlink {
                    uri: "https://example.com/".to_owned(),
                    text: text.to_owned(),
                    word: text.to_owned(),
                    cut,
                },
            ));
            let pending = app.w.link_confirm.take().expect("asks first");
            assert_eq!(pending.why, hyperlinks::Why::LongText);
        }
        assert!(opened().is_empty());
    }

    #[test]
    fn plain_urls_in_the_text_open_through_the_same_opener() {
        let mut app = app_with_fake_opener();
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::OpenLink("https://plain.example/x".to_owned()),
        ));
        assert_eq!(opened(), ["https://plain.example/x"]);
    }

    #[test]
    fn plain_urls_with_a_user_name_or_an_international_host_ask_first() {
        let mut app = app_with_fake_opener();
        let id = app.focused().id;
        for (url, why) in [
            (
                "https://paypal.com@evil.example/",
                hyperlinks::Why::UserInfo,
            ),
            ("https://user@host.example/", hyperlinks::Why::UserInfo),
            ("https://аррӏе.com/", hyperlinks::Why::IdnHost),
        ] {
            let _ = app.update(Message::View(id, ViewEvent::OpenLink(url.to_owned())));
            let pending = app.w.link_confirm.take().expect(url);
            assert_eq!((pending.uri.as_str(), pending.why), (url, why));
        }
        assert!(opened().is_empty());
    }

    #[test]
    fn a_link_is_judged_with_the_text_glued_to_it() {
        let mut app = app_with_fake_opener();
        let id = app.focused().id;
        // The link shows `paypal`, plain text `.com` follows it.
        let _ = app.update(Message::View(
            id,
            ViewEvent::OpenHyperlink {
                uri: "https://evil.example/".to_owned(),
                text: "paypal".to_owned(),
                word: "paypal.com".to_owned(),
                cut: false,
            },
        ));
        let pending = app.w.link_confirm.take().expect("asks first");
        assert_eq!(pending.why, hyperlinks::Why::TextDiffers);
        // Glued text cannot hide what the link itself shows.
        let _ = app.update(Message::View(
            id,
            ViewEvent::OpenHyperlink {
                uri: "https://evil.example/".to_owned(),
                text: "paypal.com".to_owned(),
                word: "x@paypal.com".to_owned(),
                cut: false,
            },
        ));
        assert!(app.w.link_confirm.take().is_some());
        assert!(opened().is_empty());
    }

    #[test]
    fn a_text_that_shows_another_address_asks_and_cancel_is_the_default() {
        let mut app = app_with_fake_opener();
        click_hyperlink(&mut app, "https://paypal.com", "https://evil.example/login");
        assert!(opened().is_empty(), "nothing opens before the answer");
        let pending = app.w.link_confirm.clone().expect("asks first");
        assert_eq!(pending.why, hyperlinks::Why::TextDiffers);
        assert_eq!(pending.uri, "https://evil.example/login");
        let _ = linkcard::dialog(&pending, 1.0, None);
        // Enter cancels.
        enter(&mut app);
        assert!(app.w.link_confirm.is_none());
        assert!(opened().is_empty());
        // Escape cancels, also after Tab moved to "Open anyway".
        click_hyperlink(&mut app, "paypal.com", "https://evil.example/login");
        let _ = linkcard::dialog(app.w.link_confirm.as_ref().unwrap(), 1.0, Some(0));
        named_key(&mut app, Named::Tab, Modifiers::empty());
        assert_eq!(app.w.confirm_focus.shown(), Some(1));
        assert!(app.w.link_confirm.is_some(), "Tab alone decides nothing");
        escape(&mut app);
        assert!(app.w.link_confirm.is_none());
        assert!(opened().is_empty());
        // A click beside the card (the Cancel message) cancels too.
        click_hyperlink(&mut app, "paypal.com", "https://evil.example/login");
        let _ = app.update(Message::LinkCard(linkcard::Msg::Cancel));
        assert!(app.w.link_confirm.is_none());
        assert!(opened().is_empty());
    }

    #[test]
    fn open_anyway_opens_exactly_the_target_and_only_by_tab_then_space_or_the_button() {
        let mut app = app_with_fake_opener();
        click_hyperlink(
            &mut app,
            "https://paypal.com",
            "https://evil.example/login?x=1",
        );
        let _ = linkcard::dialog(app.w.link_confirm.as_ref().unwrap(), 1.0, None);
        named_key(&mut app, Named::Tab, Modifiers::empty());
        named_key(&mut app, Named::Space, Modifiers::empty());
        assert!(app.w.link_confirm.is_none());
        assert_eq!(opened(), ["https://evil.example/login?x=1"]);
        // The button does the same.
        click_hyperlink(&mut app, "paypal.com", "https://evil.example/other");
        let _ = app.update(Message::LinkCard(linkcard::Msg::Open));
        assert_eq!(
            opened(),
            [
                "https://evil.example/login?x=1",
                "https://evil.example/other"
            ]
        );
        // An answer without a question does nothing.
        let _ = app.update(Message::LinkCard(linkcard::Msg::Open));
        assert_eq!(opened().len(), 2);
    }

    #[test]
    fn an_internationalised_host_asks_whatever_the_text_says() {
        let mut app = app_with_fake_opener();
        click_hyperlink(&mut app, "click here", "https://аррӏе.com/");
        let pending = app.w.link_confirm.clone().expect("asks");
        assert_eq!(pending.why, hyperlinks::Why::IdnHost);
        assert_eq!(pending.host(), "xn--80ak6aa92e.com");
        assert!(opened().is_empty());
    }

    #[test]
    fn the_link_question_blocks_input_for_the_shell_behind_it() {
        let mut app = app_with_fake_opener();
        click_hyperlink(&mut app, "https://paypal.com", "https://evil.example/");
        let _ = app.update(press(
            Key::Character("x".into()),
            Modifiers::empty(),
            Some("x"),
        ));
        assert!(app.w.link_confirm.is_some(), "other keys change nothing");
        let _ = app.update(Message::Paste(Some("echo pasted\n".to_owned())));
        assert!(app.w.pending_paste.is_none() && app.w.pending_run.is_none());
    }

    #[test]
    fn the_link_question_builds_in_every_scheme_scales_and_languages() {
        let pending = linkcard::Pending::new(
            "https://paypal.com",
            "https://evil.example/",
            hyperlinks::Why::TextDiffers,
        );
        for lang in [i18n::Lang::En, i18n::Lang::De] {
            i18n::set_language(lang);
            for (scheme, percent) in crate::schemes::scale_cases() {
                colors::set_scheme(scheme);
                theme::dim::set_ui_scale(percent);
                for shown in [None, Some(0), Some(1)] {
                    let _ = linkcard::dialog(&pending, 1.0, shown);
                }
            }
        }
        i18n::set_language(i18n::Lang::En);
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn the_confirmations_build_with_the_ring_in_every_scheme_and_scales() {
        let app = app();
        for (scheme, percent) in crate::schemes::scale_cases() {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            for shown in [None, Some(0), Some(1)] {
                let run = pending_run_for(&app, "reboot\n");
                let _ = guard::confirm_dialog(&run, 1.0, shown);
                let paste = crate::modules::broadcast::ring::PendingPaste {
                    source: app.focused().id,
                    text: "a\nb".into(),
                    targets: vec![1, 2, 3],
                    snippet: None,
                    editor: false,
                };
                let _ = crate::modules::broadcast::ring::confirm_dialog(&paste, 1.0, shown);
            }
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    #[test]
    fn the_context_menu_is_operated_with_the_arrow_keys() {
        let mut app = app();
        let id = app.focused().id;
        let open = |app: &mut App| {
            let _ = app.update(Message::View(
                id,
                ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: None,
                },
            ));
        };
        open(&mut app);
        assert_eq!(app.w.menu_highlight, None);
        // The last row: after the recording entry come the scrollback's ("Toggle bookmark" last).
        let rows = menu::choices(&app.w.menu.expect("open"), &app.keymap).len();
        assert!(rows > 12, "{rows}");
        // Down skips "Copy" (no selection) and lands on "Paste"; Up from there wraps to the last row.
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(app.w.menu_highlight, Some(1));
        named_key(&mut app, Named::ArrowUp, Modifiers::empty());
        assert_eq!(app.w.menu_highlight, Some(rows - 1));
        named_key(&mut app, Named::Home, Modifiers::empty());
        assert_eq!(app.w.menu_highlight, Some(1));
        named_key(&mut app, Named::End, Modifiers::empty());
        assert_eq!(app.w.menu_highlight, Some(rows - 1));
        assert!(app.w.menu.is_some());
        // Escape only closes the menu.
        escape(&mut app);
        assert!(app.w.menu.is_none());
        // Down three times: Search. Enter chooses it and closes the menu.
        open(&mut app);
        assert_eq!(
            app.w.menu_highlight, None,
            "a new menu starts without a highlight"
        );
        for _ in 0..3 {
            named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        }
        assert_eq!(app.w.menu_highlight, Some(3));
        assert!(app.focused().search.is_none());
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.menu.is_none());
        assert!(app.focused().search.is_some(), "the highlighted entry ran");
        // With no highlight Enter and Space just close the menu (and go on as keys).
        let _ = app.update(Message::Menu(menu::Message::Close));
        open(&mut app);
        named_key(&mut app, Named::Space, Modifiers::empty());
        assert!(app.w.menu.is_none());
        // Any other key closes the menu, as before.
        open(&mut app);
        named_key(&mut app, Named::Tab, Modifiers::empty());
        assert!(app.w.menu.is_none());
    }

    #[test]
    fn the_keyboard_menu_opens_above_a_cursor_on_the_last_row() {
        let mut app = quiet_app();
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::Resized(Size::new(800.0, 760.0)),
        ));
        // Room for the menu above the last row, with its entry "Customise the window".
        app.w.window_height = 830.0;
        app.focused()
            .origin
            .set(Some(iced::Point::new(100.0, 50.0)));
        blocks::tests::feed_session(&app.focused().session, &"line\r\n".repeat(60));
        let (row, _) = app
            .focused()
            .session
            .cursor_on_screen()
            .expect("cursor on screen");
        let lines = usize::from(app.focused().session.window_size().num_lines);
        assert_eq!(row, lines - 1, "the cursor is on the last row");
        named_key(&mut app, Named::F10, Modifiers::SHIFT);
        let state = app.w.menu.expect("Shift+F10 opens the menu");
        let size = menu::size(&state, &app.keymap);
        let line_top = 50.0 + row as f32 * app.metrics.height;
        // It ends just above the cursor line, which stays visible.
        assert!(
            (state.position.y + size.height - line_top).abs() < 0.01,
            "{state:?} {size:?} {line_top}"
        );
        assert!(state.position.y >= 0.0);
    }

    #[test]
    fn copy_on_select_leaves_the_clipboard_alone_for_blank_cells() {
        let mut app = quiet_app();
        app.settings.terminal.copy_on_select = true;
        let id = app.focused().id;
        blocks::tests::feed_session(&app.focused().session, "ab      cd\r\n");
        let select = |app: &mut App, last: usize| {
            let point = |column| alacritty_terminal::index::Point::new(Line(0), Column(column));
            let start = Selecting::Start {
                kind: SelectionType::Simple,
                point: point(3),
                side: Side::Left,
            };
            let _ = app.update(Message::View(id, ViewEvent::Select(start)));
            let update = Selecting::Update {
                point: point(last),
                side: Side::Right,
            };
            let _ = app.update(Message::View(id, ViewEvent::Select(update)));
            app.update(Message::View(id, ViewEvent::Select(Selecting::End)))
                .units()
        };
        // Blanks only: nothing is published, the selection stays.
        assert_eq!(select(&mut app, 6), 0);
        assert!(app.focused().session.selection_text().is_some());
        // With text in it, it is published as before.
        assert!(select(&mut app, 8) > 0);
    }

    #[test]
    fn the_context_menu_opens_from_the_keyboard_at_the_text_cursor() {
        let mut app = quiet_app();
        let shift_f10 = |app: &mut App| named_key(app, Named::F10, Modifiers::SHIFT);
        // Before the pane was ever drawn: in the middle of the window.
        shift_f10(&mut app);
        let state = app.w.menu.expect("Shift+F10 opens the menu");
        assert_eq!(
            state.position,
            iced::Point::new(app.w.window_width / 2.0, app.w.window_height / 2.0)
        );
        assert!(!state.can_copy);
        assert!(!state.block_only);
        // The first entry that can be chosen is highlighted: "Paste" ("Copy" needs a selection).
        assert_eq!(app.w.menu_highlight, Some(1));
        // The key that opened it closes it again.
        shift_f10(&mut app);
        assert!(app.w.menu.is_none());
        // Drawn at (100, 50): just below the cell of the text cursor, at its left edge.
        let id = app.focused().id;
        let area = Size::new(800.0, 400.0);
        let _ = app.update(Message::View(id, ViewEvent::Resized(area)));
        app.focused()
            .origin
            .set(Some(iced::Point::new(100.0, 50.0)));
        blocks::tests::feed_session(&app.focused().session, "first\r\n$ ab");
        let (width, height) = (app.metrics.width, app.metrics.height);
        named_key(&mut app, Named::ContextMenu, Modifiers::empty());
        assert_eq!(
            app.w.menu.map(|state| state.position),
            Some(iced::Point::new(100.0 + 4.0 * width, 50.0 + 2.0 * height))
        );
        // Arrow keys, Enter and Escape work as in a menu opened with the mouse.
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(app.w.menu_highlight, Some(2));
        escape(&mut app);
        assert!(app.w.menu.is_none());
        named_key(&mut app, Named::ContextMenu, Modifiers::empty());
        for _ in 0..2 {
            named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        }
        assert_eq!(app.w.menu_highlight, Some(3));
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.menu.is_none());
        assert!(app.focused().search.is_some(), "\"Search\" ran");
        // While the search bar (or a name field) is open the keys only go back to it.
        named_key(&mut app, Named::ContextMenu, Modifiers::empty());
        shift_f10(&mut app);
        assert!(app.w.menu.is_none());
        escape(&mut app);
        assert!(app.focused().search.is_none());
        let _ = app.run_action(Action::RenameTab);
        shift_f10(&mut app);
        assert!(app.w.menu.is_none());
        escape(&mut app);
        assert!(app.w.tab_rename.is_none());
        // A hidden cursor (or one scrolled out of view): in the middle of the pane.
        blocks::tests::feed_session(&app.focused().session, "\x1b[?25l");
        shift_f10(&mut app);
        assert_eq!(
            app.w.menu.map(|state| state.position),
            Some(iced::Point::new(100.0 + 400.0, 50.0 + 200.0))
        );
        // A selection of text makes "Copy" available, also from the keyboard.
        shift_f10(&mut app);
        app.focused().session.select_all();
        shift_f10(&mut app);
        assert!(app.w.menu.is_some_and(|state| state.can_copy));
        assert_eq!(app.w.menu_highlight, Some(0));
    }

    #[test]
    fn copy_is_greyed_out_for_a_selection_of_blank_cells() {
        let mut app = quiet_app();
        let id = app.focused().id;
        blocks::tests::feed_session(&app.focused().session, "ab      cd\r\n");
        let select = |app: &App, from: usize, to: usize| {
            let session = &app.focused().session;
            session.start_selection(
                SelectionType::Simple,
                Point::new(Line(0), Column(from)),
                Side::Left,
            );
            session.update_selection(Point::new(Line(0), Column(to)), Side::Right);
        };
        let menu_copy = |app: &mut App| {
            let _ = app.update(Message::View(
                id,
                ViewEvent::ContextMenu {
                    position: iced::Point::new(10.0, 20.0),
                    block: None,
                },
            ));
            app.w.menu.take().expect("menu").can_copy
        };
        // Only the spaces between "ab" and "cd": selected, but nothing to copy.
        select(&app, 3, 6);
        assert!(app.focused().session.has_selection());
        assert!(!menu_copy(&mut app));
        assert!(!app.palette_snapshot().has_selection);
        let copy_offered = |app: &App| {
            palette_entries::build(&app.palette_snapshot())
                .iter()
                .any(|entry| entry.command == palette_entries::Command::Action(Action::Copy))
        };
        assert!(!copy_offered(&app));
        // One letter in it is enough.
        select(&app, 3, 8);
        assert!(menu_copy(&mut app));
        assert!(copy_offered(&app));
    }

    #[test]
    fn the_bars_can_be_focused_and_pressed_from_the_keyboard() {
        let mut app = app();
        let offered = |app: &App| {
            palette_entries::build(&app.palette_snapshot())
                .iter()
                .any(|e| e.command == palette_entries::Command::Action(Action::FocusBars))
        };
        // No bar: the shortcut does nothing, and the palette does not offer it.
        let _ = app.view();
        chord(&mut app, "n");
        assert!(app.w.bar_focus.is_none());
        assert!(!offered(&app));
        app.add_notice("The config file has a problem.".to_owned());
        assert!(offered(&app));
        let _ = app.view();
        chord(&mut app, "n");
        assert_eq!(
            app.w.bar_focus.as_ref().and_then(focus::Ring::shown),
            Some(0)
        );
        // The view with the ring on the notice bar's button.
        let _ = app.view();
        // Enter presses it (the notices go away) and the focus is back with the terminal.
        enter(&mut app);
        assert!(app.notices.is_empty());
        assert!(app.w.bar_focus.is_none());
        // Escape leaves the mode without pressing anything.
        app.add_notice("Again.".to_owned());
        let _ = app.view();
        chord(&mut app, "n");
        assert!(app.w.bar_focus.is_some());
        escape(&mut app);
        assert!(app.w.bar_focus.is_none());
        assert_eq!(app.notices.len(), 1);
    }

    #[test]
    fn panes_are_moved_with_the_keyboard_and_the_focus_follows() {
        let mut app = app_with_panes(3);
        let at_edge = tab_panes(&app, 0);
        let focused = app.focused().id;
        let position = |app: &App| {
            tab_panes(app, 0)
                .iter()
                .position(|id| *id == focused)
                .unwrap()
        };
        let start = position(&app);
        assert_eq!(start, 2, "the newest pane is last and has the focus");
        // Right of the last pane there is nothing: no change.
        let _ = app.run_action(Action::MovePaneRight);
        assert_eq!(tab_panes(&app, 0), at_edge);
        // Left: swaps with its neighbour; the same pane keeps the focus.
        let _ = app.run_action(Action::MovePaneLeft);
        assert_ne!(tab_panes(&app, 0), at_edge);
        assert_eq!(app.focused().id, focused);
        // Back again.
        let _ = app.run_action(Action::MovePaneRight);
        assert_eq!(tab_panes(&app, 0), at_edge);
        // The shortcut does the same, and a maximised pane does not move.
        let chord_keys = |app: &mut App, named: Named| {
            let _ = app.update(press(
                Key::Named(named),
                Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT,
                None,
            ));
        };
        chord_keys(&mut app, Named::ArrowLeft);
        assert_ne!(tab_panes(&app, 0), at_edge);
        chord_keys(&mut app, Named::ArrowRight);
        assert_eq!(tab_panes(&app, 0), at_edge);
        chord(&mut app, "x");
        assert!(app.tab().panes.maximized().is_some());
        chord_keys(&mut app, Named::ArrowLeft);
        assert_eq!(
            tab_panes(&app, 0),
            at_edge,
            "nothing moves while a pane is maximised"
        );
        // A single pane: nothing to do, nothing offered.
        let mut single = self::app();
        for action in [
            Action::MovePaneLeft,
            Action::MovePaneRight,
            Action::MovePaneUp,
            Action::MovePaneDown,
        ] {
            let _ = single.run_action(action);
            assert_eq!(single.tab().panes.len(), 1);
            assert!(!palette_entries::build(&single.palette_snapshot())
                .iter()
                .any(|e| e.command == palette_entries::Command::Action(action)));
        }
        // With several panes the palette offers them (and shows the shortcut).
        let app = app_with_panes(2);
        let entries = palette_entries::build(&app.palette_snapshot());
        let entry = entries
            .iter()
            .find(|e| e.command == palette_entries::Command::Action(Action::MovePaneLeft))
            .expect("offered");
        assert_eq!(entry.shortcut.as_deref(), Some("Ctrl+Shift+Alt+Left"));
    }

    // ---- "What's new" ----

    fn whats_new_dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::missing(tag)
    }

    const THIS_VERSION: &str = env!("CARGO_PKG_VERSION");

    #[test]
    fn the_card_opens_after_an_update_once() {
        let dir = whats_new_dir("update");
        whatsnew::write_last_seen(&dir, "0.5.1").unwrap();
        let mut app = app();
        assert!(
            app.w.whats_new.is_none(),
            "test builds never read the real state folder"
        );
        app.check_whats_new(Some(&dir), true, THIS_VERSION);
        let card = app
            .w
            .whats_new
            .as_ref()
            .expect("an older version was remembered");
        assert_eq!(
            card.shown().map(|e| e.version.as_str()),
            Some(THIS_VERSION),
            "opens on the running version"
        );
        // Remembered as soon as it is shown: the next start is quiet, also if it was never dismissed.
        assert_eq!(
            whatsnew::read_last_seen(&dir).as_deref(),
            Some(THIS_VERSION)
        );
        let mut again = self::app();
        again.check_whats_new(Some(&dir), true, THIS_VERSION);
        assert!(again.w.whats_new.is_none());
        // Dismissing closes it.
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.whats_new.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_card_on_the_first_start_or_for_the_same_version() {
        let dir = whats_new_dir("quiet");
        // The very first start: nothing is new; the version is remembered.
        let mut app = app();
        app.check_whats_new(Some(&dir), false, THIS_VERSION);
        assert!(app.w.whats_new.is_none());
        assert_eq!(
            whatsnew::read_last_seen(&dir).as_deref(),
            Some(THIS_VERSION)
        );
        // The same version.
        app.check_whats_new(Some(&dir), true, THIS_VERSION);
        assert!(app.w.whats_new.is_none());
        // An update from a version that did not remember anything: this version's notes.
        let other = whats_new_dir("quiet-upgrade");
        app.check_whats_new(Some(&other), true, THIS_VERSION);
        let shown = app
            .w
            .whats_new
            .as_ref()
            .and_then(|card| card.shown())
            .map(|entry| entry.version.clone());
        assert_eq!(shown.as_deref(), Some(THIS_VERSION));
        // No state folder: nothing.
        let mut nowhere = self::app();
        nowhere.check_whats_new(None, true, THIS_VERSION);
        assert!(nowhere.w.whats_new.is_none());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[test]
    fn the_palette_opens_the_latest_releases_and_escape_closes_them() {
        let mut app = app();
        chord(&mut app, "p");
        palette_query(&mut app, "what");
        enter(&mut app);
        assert!(app.w.palette.is_none());
        let card = app
            .w
            .whats_new
            .as_ref()
            .expect("the palette entry opens the card");
        assert_eq!(card.shown().map(|e| e.version.as_str()), Some(THIS_VERSION));
        let _ = app.view();
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.whats_new.is_none());
        // The German name finds it too, and the card also closes with a key a text field captured.
        i18n::set_language(i18n::Lang::De);
        chord(&mut app, "p");
        palette_query(&mut app, "Neuigkeiten");
        enter(&mut app);
        i18n::set_language(i18n::Lang::En);
        assert!(app.w.whats_new.is_some());
        let _ = app.update(Message::SearchKey(escape_event()));
        assert!(app.w.whats_new.is_none());
        // Enter and the close button close it as well.
        let _ = app.open_whats_new();
        enter(&mut app);
        assert!(app.w.whats_new.is_none());
        let _ = app.open_whats_new();
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Close));
        assert!(app.w.whats_new.is_none());
        // A late message for the closed card does nothing.
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Scrolled(300.0)));
        assert!(app.w.whats_new.is_none());
    }

    #[test]
    fn keys_do_not_reach_the_shell_while_the_card_is_open() {
        let mut app = app();
        let _ = app.open_whats_new();
        let _ = app.view();
        type_text(&mut app, "echo leaked-61");
        for named in [
            Named::ArrowDown,
            Named::ArrowUp,
            Named::PageDown,
            Named::PageUp,
            Named::End,
            Named::Home,
            Named::Tab,
        ] {
            named_key(&mut app, named, Modifiers::empty());
            assert!(
                app.w.whats_new.is_some(),
                "{named:?} only scrolls or moves the focus"
            );
        }
        // The shortcuts of the app do nothing either (no new tab behind the card).
        chord(&mut app, "t");
        assert_eq!(app.w.tabs.len(), 1);
        // A paste from the context menu or the middle button is dropped.
        let _ = app.update(Message::Paste(Some("echo leaked-62\n".into())));
        // Space on the focused close button closes it.
        let _ = app.view();
        let _ = app.update(press(
            Key::Named(Named::Space),
            Modifiers::empty(),
            Some(" "),
        ));
        assert!(app.w.whats_new.is_none());
        type_text(&mut app, "echo shown-61");
        enter(&mut app);
        assert!(wait_for(&app, "shown-61"), "{}", screen(&app));
        assert!(!screen(&app).contains("leaked"), "{}", screen(&app));
    }

    #[test]
    fn the_whats_new_buttons_pages_and_switch_work() {
        let mut app = app();
        app.w.menu = None;
        let _ = app.open_whats_new();
        let _ = app.view();
        // Left and right page through the versions.
        let before = app
            .w
            .whats_new
            .as_ref()
            .unwrap()
            .shown()
            .unwrap()
            .version
            .clone();
        named_key(&mut app, Named::ArrowLeft, Modifiers::empty());
        let older = app
            .w
            .whats_new
            .as_ref()
            .unwrap()
            .shown()
            .unwrap()
            .version
            .clone();
        assert_ne!(before, older);
        named_key(&mut app, Named::ArrowRight, Modifiers::empty());
        assert_eq!(
            app.w.whats_new.as_ref().unwrap().shown().unwrap().version,
            before
        );
        // The switch is the setting, and it is saved with it.
        assert!(app.settings.general.whats_new);
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Auto(false)));
        assert!(!app.settings.general.whats_new);
        // The button of a card opens its settings page and closes the window.
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Select(0)));
        let index = {
            let card = app.w.whats_new.as_ref().unwrap();
            let notes = card.shown().unwrap().notes.expect("highlights");
            notes
                .highlights
                .iter()
                .position(|h| matches!(h.action, whatsnew_data::Action::Settings(_)))
                .expect("a card that opens a page")
        };
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Try(index)));
        assert!(app.w.whats_new.is_none());
        assert!(app.settings_dialog.is_some(), "the settings are open");
        // A late "Try" for a closed window does nothing.
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Try(0)));
    }

    #[test]
    fn the_whats_new_link_goes_through_the_link_rules() {
        let mut app = app_with_fake_opener();
        let before = opened().len();
        let _ = app.open_whats_new();
        let _ = app.update(Message::WhatsNew(whatsnew::Msg::Releases));
        // The address is the releases page; it opens only through the opener (or asks first).
        let asked = app.w.link_confirm.is_some();
        let new: Vec<String> = opened().into_iter().skip(before).collect();
        assert!(
            asked || new == [whatsnew::RELEASES_URL.to_owned()],
            "asked {asked}, opened {new:?}"
        );
    }

    #[test]
    fn the_card_appears_with_a_fade_and_builds_in_every_scheme() {
        let mut app = animated_app();
        let _ = app.update(Message::AnimTick);
        let _ = app.open_whats_new();
        let _ = app.update(Message::AnimTick);
        assert!(app.w.anims.is_active(), "the card fades in");
        for (scheme, percent) in crate::schemes::scale_cases() {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            let _ = app.view();
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
    }

    // ---- Recording output ----

    fn recording_dir(tag: &str) -> crate::test_dir::TempDir {
        crate::test_dir::TempDir::sub(tag)
    }

    /// An app whose recordings go below `dir` (never into the real documents folder).
    fn recording_app(dir: &Path) -> App {
        let mut app = app();
        set_recording_dir(&mut app, dir);
        app
    }

    fn set_recording_dir(app: &mut App, dir: &Path) {
        app.recording_env = recorder::Env {
            home: Some(dir.join("home")),
            xdg_config_home: Some(dir.join("config")),
            xdg_documents_dir: Some(dir.join("docs")),
        };
    }

    fn recording_path(app: &App, id: PaneId) -> PathBuf {
        app.pane_by_id(id)
            .and_then(|pane| pane.recording.as_ref())
            .expect("the pane records")
            .path
            .clone()
    }

    /// The recording at `path` once its writer has written the end line (at most 10 s).
    /// Not `recorder::wait_for_writers`: that waits for every writer of the process, those of
    /// the recordings other tests run at the same time too.
    fn ended_recording(path: &Path) -> String {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            if text.contains("# Ended: ") || Instant::now() >= end {
                return text;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn log_files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("docs").join("patina-protokolle"))
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default();
        files.sort();
        files
    }

    fn lines_of(app: &App, id: PaneId) -> usize {
        usize::from(app.pane_by_id(id).unwrap().session.window_size().num_lines)
    }

    #[test]
    fn recording_from_the_menu_shows_the_pill_and_notices_and_writes_plain_text() {
        use std::os::unix::fs::PermissionsExt;
        let dir = recording_dir("menu");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        let area = Size::new(800.0, 400.0);
        let _ = app.update(Message::View(id, ViewEvent::Resized(area)));
        let before = lines_of(&app, id);
        assert!(!app.focused().has_strip(false));

        // The right-click menu offers to start.
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        let state = app.w.menu.expect("menu");
        assert_eq!(state.recording, Some((id, false)));
        let labels: Vec<_> = menu::extras(&state)
            .iter()
            .map(|extra| extra.label)
            .collect();
        let record = labels
            .iter()
            .position(|label| *label == "Start evidence log");
        assert_eq!(
            record.map(|at| labels[at + 1]),
            Some("Save scrollback to a file"),
            "{labels:?}"
        );
        let _ = app.update(Message::Menu(menu::Message::ToggleRecording(id)));
        assert!(app.w.menu.is_none());

        // The pane records: pill row, a hint with the path, a private file in the default folder.
        assert!(app.focused().session.is_recording());
        assert!(
            app.focused().has_strip(false),
            "the REC pill needs the header row"
        );
        let path = recording_path(&app, id);
        assert_eq!(
            path.parent(),
            Some(dir.join("docs").join("patina-protokolle").as_path())
        );
        assert!(path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("pane-"));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let hint = app
            .notices
            .iter()
            .find(|notice| notice.starts_with("Evidence log: "))
            .expect("start hint")
            .clone();
        assert!(
            hint.contains(&path.display().to_string())
                && hint.contains("may contain secrets shown on screen"),
            "{hint}"
        );
        // The header row cost the shell one row of its size.
        let shrunk = Size::new(area.width, area.height - panename::strip_height());
        assert_eq!(lines_of(&app, id), grid_size(shrunk, app.metrics).lines);
        assert!(lines_of(&app, id) < before);
        let _ = app.view();

        // While recording the menu offers to stop.
        let _ = app.update(Message::View(
            id,
            ViewEvent::ContextMenu {
                position: iced::Point::new(10.0, 20.0),
                block: None,
            },
        ));
        assert!(menu::extras(&app.w.menu.unwrap())
            .iter()
            .any(|extra| extra.label == "Stop evidence log"));
        app.w.menu = None;

        type_text(&mut app, "echo recorded-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "recorded-42"), "{}", screen(&app));
        // The pill stops it.
        let _ = app.update(Message::RecordingStop(id));
        assert!(!app.focused().session.is_recording() && app.focused().recording.is_none());
        assert!(!app.focused().has_strip(false));
        assert_eq!(lines_of(&app, id), before, "the row is given back");
        assert!(
            !app.notices
                .iter()
                .any(|notice| notice.starts_with("Evidence log: ")),
            "{:?}",
            app.notices
        );
        assert!(
            app.notices
                .iter()
                .any(|notice| *notice == format!("Evidence log saved: {}", path.display())),
            "{:?}",
            app.notices
        );

        let text = ended_recording(&path);
        assert!(
            text.starts_with("# Patina evidence log 1\n# Started: 20"),
            "{text}"
        );
        assert!(text.contains(&format!("\n# Patina: {}\n", env!("CARGO_PKG_VERSION"))));
        // The header names this computer's user (the prompt shows no other).
        assert!(text.contains("\n# User: "), "{text}");
        assert!(
            text.lines().any(|line| line.ends_with(" | recorded-42")),
            "{text}"
        );
        assert!(
            text.contains("echo recorded-$((6*7))"),
            "the shell's echo of the typed command is in it"
        );
        assert!(
            text.trim_end()
                .lines()
                .last()
                .unwrap()
                .starts_with("# Ended: 20"),
            "{text}"
        );
        assert!(
            !text.contains('\u{1b}') && !text.contains('\r'),
            "plain text only: {text:?}"
        );
        // Nothing is written after the stop, and a second stop does nothing.
        let _ = app.update(Message::RecordingStop(id));
        assert_eq!(log_files(&dir).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_palette_offers_start_or_stop_for_the_focused_pane() {
        let dir = recording_dir("palette");
        let mut app = recording_app(&dir);
        let find = |app: &App| {
            palette_entries::build(&app.palette_snapshot())
                .into_iter()
                .filter(|entry| {
                    entry.command
                        == palette_entries::Command::Run("case.evidence.toggle".to_owned())
                })
                .map(|entry| entry.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(find(&app), ["Start evidence log"]);
        let _ = app.run_palette_command(palette_entries::Command::Run(
            "case.evidence.toggle".to_owned(),
        ));
        assert!(app.focused().session.is_recording());
        assert_eq!(find(&app), ["Stop evidence log"]);
        let _ = app.run_palette_command(palette_entries::Command::Run(
            "case.evidence.toggle".to_owned(),
        ));
        assert!(!app.focused().session.is_recording());
        assert_eq!(find(&app), ["Start evidence log"]);
        // Through the palette's own list, in German too.
        i18n::set_language(i18n::Lang::De);
        let entries = palette_entries::build(&app.palette_snapshot());
        let entry = entries
            .iter()
            .find(|entry| {
                entry.command == palette_entries::Command::Run("case.evidence.toggle".to_owned())
            })
            .unwrap();
        assert_eq!(entry.title, "Nachweis-Protokoll starten");
        i18n::set_language(i18n::Lang::En);
        // An ended pane cannot be recorded.
        let id = app.focused().id;
        app.focused_mut().status = connection::Status::Ended { code: Some(0) };
        assert!(find(&app).is_empty());
        let _ = app.update(Message::Menu(menu::Message::ToggleRecording(id)));
        assert!(!app.focused().session.is_recording());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn panes_record_independently_and_broadcast_does_not_record() {
        let dir = recording_dir("two");
        let mut app = recording_app(&dir);
        let first = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
        let second = app.focused().id;
        assert_ne!(first, second);
        let _ = app.start_recording(first);
        assert!(app.pane_by_id(first).unwrap().session.is_recording());
        assert!(
            !app.pane_by_id(second).unwrap().session.is_recording(),
            "recording is per pane"
        );
        // Broadcast to both panes records only the one that was started.
        app.set_broadcast(0, true);
        assert!(!app.pane_by_id(second).unwrap().session.is_recording());
        app.set_broadcast(0, false);
        assert_eq!(log_files(&dir).len(), 1);
        // The second one gets its own file (same second: a numbered name).
        let _ = app.start_recording(second);
        let files = log_files(&dir);
        assert_eq!(files.len(), 2, "{files:?}");
        assert_ne!(recording_path(&app, first), recording_path(&app, second));
        // Stopping one leaves the other running.
        let _ = app.stop_recording(first);
        assert!(!app.pane_by_id(first).unwrap().session.is_recording());
        assert!(app.pane_by_id(second).unwrap().session.is_recording());
        let _ = app.stop_recording(second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A dead event loop sends no `Exit`, so a recording of a kept connection is still open
    /// when the pane is connected again: it is finished and reported, not dropped.
    #[test]
    fn reconnecting_finishes_a_recording_the_ended_connection_left_open() {
        let dir = recording_dir("reconnect");
        let mut app = app_with_host();
        set_recording_dir(&mut app, &dir);
        let id = app.focused().id;
        let _ = app.update(Message::View(
            id,
            ViewEvent::Resized(Size::new(800.0, 400.0)),
        ));
        let _ = app.start_recording(id);
        let path = recording_path(&app, id);
        let handle = app.tab().focus();
        app.w.tabs[0]
            .panes
            .get_mut(handle)
            .unwrap()
            .session
            .simulate_dead_loop();
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert!(matches!(
            status_of(&app, id),
            connection::Status::Ended { .. }
        ));
        assert!(app.pane_by_id(id).unwrap().session.is_recording());
        // What the old connection's prompt said.
        {
            let pane = app.pane_mut(id).unwrap();
            blocks::tests::feed_session(&pane.session, "admin@db1:~$ ");
            let term = pane.session.term.lock();
            pane.prompt.refresh(&term, pane.session.blocks());
        }
        assert!(app.pane_by_id(id).unwrap().prompt.header_row());
        let lines = lines_of(&app, id);
        let _ = app.connect_pane(id);
        assert!(status_of(&app, id).is_running());
        let pane = app.pane_by_id(id).unwrap();
        // The new connection starts without the old prompt's user@host, in the same size.
        assert_eq!(pane.prompt.current(), None);
        assert!(pane.prompt.header_row());
        assert!(pane.recording.is_none());
        assert!(!pane.session.is_recording());
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.starts_with("Evidence log saved: ")),
            "{:?}",
            app.notices
        );
        assert!(ended_recording(&path).contains("# Ended: "));
        assert_eq!(lines_of(&app, id), lines);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_a_pane_or_tab_finishes_the_file() {
        let dir = recording_dir("close");
        let mut app = recording_app(&dir);
        let first = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
        let second = app.focused().id;
        let _ = app.start_recording(second);
        let path = recording_path(&app, second);
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::ClosePane)));
        assert!(app.pane_by_id(second).is_none());
        let text = ended_recording(&path);
        assert!(
            text.trim_end()
                .lines()
                .last()
                .unwrap()
                .starts_with("# Ended: "),
            "{text}"
        );
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.starts_with("Evidence log saved: ")),
            "{:?}",
            app.notices
        );

        // The shell of a pane ends: the pane closes and the file is complete.
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
        let third = app.focused().id;
        let _ = app.start_recording(third);
        let path = recording_path(&app, third);
        let _ = app.update(Message::Term(third, TermEvent::Exit(Some(0))));
        assert!(app.pane_by_id(third).is_none());
        assert!(ended_recording(&path).contains("# Ended: "));

        // A whole tab.
        app.new_tab();
        let in_tab = app.focused().id;
        let _ = app.start_recording(in_tab);
        let path = recording_path(&app, in_tab);
        let _ = app.close_tab(1);
        assert!(ended_recording(&path).contains("# Ended: "));
        assert!(app.pane_by_id(first).is_some());
        // Quitting finishes what still runs.
        let _ = app.start_recording(first);
        let path = recording_path(&app, first);
        let _ = app.update(Message::CloseRequested);
        assert!(ended_recording(&path).contains("# Ended: "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ended_connection_finishes_its_recording_with_the_last_output() {
        let dir = recording_dir("ended");
        let mut app = app();
        set_recording_dir(&mut app, &dir);
        launch_script(&mut app, "read line; echo got-$line; exit 4");
        let id = open_host(&mut app, "web01");
        let _ = app.start_recording(id);
        assert_eq!(
            app.pane_by_id(id).unwrap().name.as_deref(),
            Some("admin@web01")
        );
        let path = recording_path(&app, id);
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("admin_web01-"),
            "{path:?}"
        );
        app.pane_by_id(id).unwrap().session.write(b"x\n".to_vec());
        finish(&mut app, id);
        assert_eq!(
            status_of(&app, id),
            connection::Status::Ended { code: Some(4) }
        );
        // The event loop reads the last output after it has reported the exit code, so the
        // recording goes on until the plain `Exit` that follows.
        assert!(
            app.pane_by_id(id).unwrap().session.is_recording(),
            "the last output is still to come"
        );
        assert!(wait_for(&app, "got-x"), "{}", screen(&app));
        let _ = app.update(Message::Term(id, TermEvent::Exit(None)));
        assert!(
            !app.pane_by_id(id).unwrap().session.is_recording(),
            "the recording ended with the process"
        );
        let text = ended_recording(&path);
        assert!(
            text.starts_with("# Patina evidence log 1\n# Started: ")
                && text.contains("\n# Pane: admin@web01\n"),
            "{text}"
        );
        assert!(
            text.lines().any(|line| line.ends_with(" | got-x")),
            "{text}"
        );
        assert!(text
            .trim_end()
            .lines()
            .last()
            .unwrap()
            .starts_with("# Ended: "));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A writer that fails at once, like a full disk.
    struct FullDisk;

    impl recorder::Output for FullDisk {}

    impl std::io::Write for FullDisk {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::ErrorKind::StorageFull.into())
        }
    }

    #[test]
    fn a_full_disk_ends_the_recording_with_a_notice_and_the_pane_keeps_working() {
        let dir = recording_dir("full");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        let path = dir.join("never-created.log");
        let started = app.with_strip_update(id, |pane| {
            pane.recording = Some(RecordingInfo {
                path: path.clone(),
                started_notice: String::new(),
            });
            pane.session.start_recording(
                Box::new(FullDisk),
                modules::case::evidence::format::Header::default(),
            )
        });
        assert!(matches!(started, Some(Ok(()))));
        type_text(&mut app, "echo still-works-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "still-works-42"), "{}", screen(&app));
        // The writer has noticed; the next wake-up of the pane ends the recording.
        let end = Instant::now() + Duration::from_secs(5);
        while app.focused().session.recording_failure().is_none() {
            assert!(Instant::now() < end, "the failure was not reported");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = app.update(Message::Term(id, TermEvent::Wakeup));
        assert!(!app.focused().session.is_recording() && !app.focused().has_strip(false));
        let notice = app
            .notices
            .iter()
            .find(|notice| notice.starts_with("Evidence log stopped:"))
            .expect("notice")
            .clone();
        assert!(
            notice.contains("the disk is full") && notice.contains("Saved so far:"),
            "{notice}"
        );
        // The terminal is unharmed.
        type_text(&mut app, "echo after-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "after-42"), "{}", screen(&app));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_problems_become_notices_and_never_a_crash() {
        let dir = recording_dir("problems");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        // A relative folder: refused, the default is used.
        app.settings.recording.folder = "relative/dir".into();
        let _ = app.start_recording(id);
        assert!(app.focused().session.is_recording());
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("relative/dir")
                    && notice.contains("not an absolute path")),
            "{:?}",
            app.notices
        );
        assert!(recording_path(&app, id).starts_with(dir.join("docs").join("patina-protokolle")));
        assert!(!Path::new("relative/dir").exists());
        let _ = app.stop_recording(id);
        // The folder of the setting is used when it is fine (created on demand).
        app.settings.recording.folder = dir.join("mine").join("logs").display().to_string();
        let _ = app.start_recording(id);
        assert!(recording_path(&app, id).starts_with(dir.join("mine").join("logs")));
        let _ = app.stop_recording(id);
        // A file where the folder should be.
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        app.settings.recording.folder = blocker.display().to_string();
        app.notices.clear();
        let _ = app.start_recording(id);
        assert!(!app.focused().session.is_recording() && !app.focused().has_strip(false));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.starts_with("Could not start the evidence log:")),
            "{:?}",
            app.notices
        );
        // No home and no folder at all.
        app.settings.recording.folder.clear();
        app.recording_env = recorder::Env::default();
        app.notices.clear();
        let _ = app.start_recording(id);
        assert!(!app.focused().session.is_recording());
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("No folder for recordings")),
            "{:?}",
            app.notices
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closing_a_pane_or_the_window_writes_the_last_output_and_the_end() {
        let dir = recording_dir("last-bytes");
        let mut app = recording_app(&dir);
        // A pane that closes on its own while the others stay.
        app.split_focused(Axis::Vertical);
        let closing = app.focused().id;
        let _ = app.start_recording(closing);
        let closing_path = recording_path(&app, closing);
        type_text(&mut app, "echo pane-last-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "pane-last-42"), "{}", screen(&app));
        let handle = app.tab().focus();
        let _ = app.close_pane(handle);
        assert!(app.pane_by_id(closing).is_none());
        // The window: recordings in every tab end with it.
        let kept = app.focused().id;
        let _ = app.start_recording(kept);
        let kept_path = recording_path(&app, kept);
        type_text(&mut app, "echo window-last-$((6*7))");
        enter(&mut app);
        assert!(wait_for(&app, "window-last-42"), "{}", screen(&app));
        let _ = app.update(Message::CloseRequested);
        for (path, needle) in [
            (closing_path, "pane-last-42"),
            (kept_path, "window-last-42"),
        ] {
            let text = ended_recording(&path);
            assert!(
                text.lines()
                    .any(|line| line.ends_with(&format!(" | {needle}"))),
                "{text}"
            );
            assert!(
                text.trim_end()
                    .lines()
                    .last()
                    .unwrap()
                    .starts_with("# Ended: "),
                "{text}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unsafe_recording_folder_is_refused_or_made_private_with_a_notice() {
        use std::os::unix::fs::PermissionsExt;
        let dir = recording_dir("unsafe-folder");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        // A symbolic link as the folder: refused, nothing is written where it points.
        let target = dir.join("target");
        std::fs::create_dir(&target).unwrap();
        let link = dir.join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        app.settings.recording.folder = link.display().to_string();
        let _ = app.start_recording(id);
        assert!(!app.focused().session.is_recording());
        assert!(
            app.notices.iter().any(|notice| notice
                == "Could not start the evidence log: the recording folder is a symbolic link"),
            "{:?}",
            app.notices
        );
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0);
        // A folder of the user that others can enter: made private, and said so.
        let open = dir.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        app.settings.recording.folder = open.display().to_string();
        app.notices.clear();
        let _ = app.start_recording(id);
        assert!(app.focused().session.is_recording());
        assert_eq!(
            std::fs::metadata(&open).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.starts_with("Other users had access")),
            "{:?}",
            app.notices
        );
        let _ = app.stop_recording(id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn old_recordings_are_cleaned_up_when_the_setting_is_applied_but_not_running_ones() {
        let dir = recording_dir("sweep");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        let _ = app.start_recording(id);
        let running = recording_path(&app, id);
        let folder = running.parent().unwrap().to_owned();
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(10 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(&running)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let old = folder.join("old-20240101-000000.log");
        std::fs::File::create(&old)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        let other = folder.join("notes.txt");
        std::fs::File::create(&other)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        // Off (the default): nothing goes.
        app.apply_settings();
        std::thread::sleep(Duration::from_millis(200));
        assert!(old.exists());
        app.settings.recording.keep_days = 7;
        app.apply_settings();
        // A changed value is used once it has settled.
        std::thread::sleep(Duration::from_millis(200));
        assert!(old.exists());
        let settled = Instant::now() + recorder::SweepPlan::SETTLE;
        app.sweep_recordings_if_due(settled);
        let end = Instant::now() + Duration::from_secs(5);
        while old.exists() {
            assert!(Instant::now() < end, "the old recording is still there");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(running.exists() && other.exists());
        // Not again before a day has passed.
        let first = app.recording_sweep.last_at().unwrap();
        app.sweep_recordings_if_due(settled + Duration::from_secs(60));
        assert_eq!(app.recording_sweep.last_at().unwrap(), first);
        let _ = app.stop_recording(id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stepping_the_days_to_keep_through_small_values_deletes_nothing() {
        let dir = recording_dir("sweep-steps");
        let mut app = recording_app(&dir);
        let id = app.focused().id;
        let _ = app.start_recording(id);
        let folder = recording_path(&app, id).parent().unwrap().to_owned();
        let _ = app.stop_recording(id);
        let five_days = std::time::SystemTime::now() - Duration::from_secs(5 * 86_400);
        let old = folder.join("old-20240101-000000.log");
        std::fs::File::create(&old)
            .unwrap()
            .set_modified(five_days)
            .unwrap();
        app.apply_settings();
        // In the settings, Off → 1 → 2 → 3 → 7 → 14 → 30 with the stepper.
        app.open_settings();
        for days in [1, 2, 3, 7, 14, 30] {
            app.settings.recording.keep_days = days;
            app.apply_settings();
            let _ = app.update(Message::Housekeeping);
        }
        // Long after, while the settings are still open: nothing.
        app.sweep_recordings_if_due(Instant::now() + Duration::from_secs(600));
        app.settings_dialog = None;
        // Closed: 30 days are used, so the 5-day-old recording stays.
        app.sweep_recordings_if_due(Instant::now() + Duration::from_secs(600));
        std::thread::sleep(Duration::from_millis(300));
        assert!(old.exists(), "a step on the way deleted the recording");
        // Settled at 3 days, it goes.
        app.settings.recording.keep_days = 3;
        app.apply_settings();
        assert!(app.housekeeping_wanted(), "the tick checks the new value");
        std::thread::sleep(Duration::from_millis(200));
        assert!(old.exists());
        app.sweep_recordings_if_due(Instant::now() + recorder::SweepPlan::SETTLE);
        let end = Instant::now() + Duration::from_secs(5);
        while old.exists() {
            assert!(Instant::now() < end, "the old recording is still there");
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restored_session_never_records() {
        let dir = recording_dir("restore");
        let file = dir.join("state").join("patina").join("session.json");
        let (mut app, _task) = App::with_state(sh(), Some(file.clone()), true);
        set_recording_dir(&mut app, &dir);
        let id = app.focused().id;
        let _ = app.start_recording(id);
        assert!(app.focused().session.is_recording());
        let _ = app.update(Message::Housekeeping);
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(!saved.to_lowercase().contains("record"), "{saved}");
        let (restored, _task) = App::with_state(sh(), Some(file), true);
        assert!(restored.w.tabs.iter().all(|tab| tab
            .panes
            .iter()
            .all(|(_, pane)| !pane.session.is_recording() && pane.recording.is_none())));
        let _ = app.stop_recording(id);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_rec_pill_builds_in_every_scheme_and_scales() {
        let dir = recording_dir("view");
        let cases = crate::schemes::all_cases();
        for (scheme, percent) in cases {
            colors::set_scheme(scheme);
            theme::dim::set_ui_scale(percent);
            let mut app = recording_app(&dir);
            let id = app.focused().id;
            let _ = app.update(Message::View(
                id,
                ViewEvent::Resized(Size::new(800.0, 400.0)),
            ));
            let _ = app.start_recording(id);
            assert!(app.focused().has_strip(false));
            let _ = app.view();
            // Together with the other pills.
            app.set_broadcast(0, true);
            let _ = app.update(Message::Menu(menu::Message::Choose(Action::SplitBeside)));
            let _ = app.update(Message::Menu(menu::Message::Choose(Action::MaximizePane)));
            let _ = app.view();
            let _ = app.stop_recording(id);
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
        theme::dim::set_ui_scale(100);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_recording_folder_setting_is_edited_and_applied_like_the_other_texts() {
        let mut state =
            settings_ui::State::with_hosts(settings_hosts::State::with_paths(None, None));
        let settings = config::Settings::default();
        let keymap = Keymap::default();
        // Typing is applied once the typing pauses (or the page is left), not on every key.
        let outcome = state.update(
            settings_ui::Message::Hosts(settings_hosts::Msg::FolderInput("/data/logs".into())),
            &settings,
            &keymap,
        );
        assert_eq!(outcome, settings_ui::Outcome::Nothing);
        // Other text fields that were never shown are not touched by it.
        match state.finish(&settings) {
            Some(new) => {
                assert_eq!(new.recording.folder, "/data/logs");
                assert_eq!(new.broadcast, settings.broadcast);
            }
            None => panic!("the typed folder is handed over when the dialog closes"),
        }
        // A relative path is kept as typed (the page warns, starting a recording refuses it).
        let _ = state.update(
            settings_ui::Message::Hosts(settings_hosts::Msg::FolderInput(" rel/x ".into())),
            &settings,
            &keymap,
        );
        assert_eq!(
            state.finish(&settings).map(|new| new.recording.folder),
            Some("rel/x".to_owned())
        );
        // The page builds with the placeholder, the hint and the warnings.
        for typed in ["", "rel/x", &"y".repeat(300)] {
            let mut dialog =
                settings_ui::State::with_hosts(settings_hosts::State::with_paths(None, None));
            dialog.category = settings_ui::Category::Terminal;
            dialog.hosts.default_folder = "~/Documents/patina-protokolle".into();
            let _ = dialog.update(
                settings_ui::Message::Hosts(settings_hosts::Msg::FolderInput(typed.into())),
                &settings,
                &keymap,
            );
            let mut app = app();
            app.settings_window = Some(app.w.key);
            app.settings_dialog = Some(dialog);
            let _ = app.view();
        }
    }

    // -- Profiles ----------------------------------------------------------

    fn profile(name: &str) -> profiles::Profile {
        profiles::Profile {
            name: name.to_owned(),
            ..profiles::Profile::default()
        }
    }

    /// Waits until the focused pane shows a line with `needle` (a profile's output; the
    /// typed command itself does not count).
    fn shows(app: &App, needle: &str) -> bool {
        wait_for(app, needle)
    }

    #[test]
    fn a_profile_starts_its_own_shell_with_its_environment_and_directory() {
        let dir = temp_dir("profile-e2e");
        let mut app = app();
        let mut work = profile("Work");
        work.shell = crate::test_env::sh();
        work.cwd = dir.to_str().unwrap().to_owned();
        work.env = vec![
            ("PTEST_FOO".into(), "from_profile".into()),
            ("PTEST_B".into(), "two words".into()),
        ];
        app.settings.profiles.list.push(work);

        app.new_tab_with(Some("Work"));
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
        // The directory is compared in the shell: a long temporary path would wrap on screen.
        type_text(
            &mut app,
            &format!(
                "echo \"[$PTEST_FOO|$PTEST_B]\"; [ \"$(pwd)\" = '{}' ] && echo in-dir-$((6*7))",
                dir.to_str().unwrap()
            ),
        );
        enter(&mut app);
        assert!(shows(&app, "[from_profile|two words]"), "{}", screen(&app));
        assert!(shows(&app, "in-dir-42"), "{}", screen(&app));

        // The first tab (the built-in profile) does not have the variable.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(app.w.tabs[0].id)));
        assert_eq!(app.focused().profile.as_deref(), Some("Default"));
        type_text(&mut app, "echo \"[${PTEST_FOO:-none}]\"");
        enter(&mut app);
        assert!(shows(&app, "[none]"), "{}", screen(&app));
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn denied_variables_never_reach_the_shell_and_the_profile_says_so() {
        let mut app = app();
        let mut odd = profile("Odd");
        // A list built by hand (as a bug or an old file could): the spawn filters again.
        odd.env = vec![
            ("LD_PRELOAD".into(), "/evil.so".into()),
            ("PTEST_OK".into(), "yes".into()),
        ];
        app.settings.profiles.list.push(odd);
        app.new_tab_with(Some("Odd"));
        type_text(&mut app, "echo \"[${LD_PRELOAD:-unset}|$PTEST_OK]\"");
        enter(&mut app);
        assert!(shows(&app, "[unset|yes]"), "{}", screen(&app));
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("LD_PRELOAD") && notice.contains("Odd")),
            "{:?}",
            app.notices
        );
        assert!(
            app.notices.iter().all(|notice| !notice.contains("evil")),
            "{:?}",
            app.notices
        );
    }

    #[test]
    fn an_unusable_shell_or_directory_falls_back_with_one_notice_each() {
        let mut app = app();
        let mut broken = profile("Broken");
        broken.shell = "/definitely/not/a/shell".into();
        broken.args = vec!["-l".into()];
        broken.cwd = "/definitely/not/a/dir".into();
        app.settings.profiles.list.push(broken);
        app.new_tab_with(Some("Broken"));
        // The pane runs (with the usual shell) and says what happened.
        assert_eq!(app.w.tabs.len(), 2);
        assert!(app.focused().status.is_running());
        assert_eq!(app.notices.len(), 2, "{:?}", app.notices);
        assert!(
            app.notices.iter().all(|notice| notice.contains("Broken")),
            "{:?}",
            app.notices
        );
        type_text(&mut app, "echo alive-$((20+22))");
        enter(&mut app);
        assert!(shows(&app, "alive-42"), "{}", screen(&app));
    }

    #[test]
    fn new_tabs_use_the_default_profile_and_a_missing_one_means_the_default() {
        let mut app = app();
        let mut work = profile("Work");
        work.env = vec![("PTEST_W".into(), "w".into())];
        app.settings.profiles.list.push(work);
        app.settings.profiles.default = "Work".into();
        // Ctrl+Shift+T and the "+" button.
        chord(&mut app, "T");
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
        let _ = app.update(Message::Title(titlebar::Event::NewTab));
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
        // The built-in profile can be asked for by name.
        app.new_tab_with(Some(profiles::BUILTIN_NAME));
        assert_eq!(app.focused().profile.as_deref(), Some("Default"));
        // A name that does not exist: the default profile.
        app.new_tab_with(Some("Gone"));
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
        // A split keeps the profile of the pane it comes from.
        let _ = app.update(Message::Title(titlebar::Event::SelectTab(app.w.tabs[0].id)));
        assert_eq!(app.focused().profile.as_deref(), Some("Default"));
        app.split_focused(Axis::Vertical);
        assert!(app
            .tab()
            .panes
            .iter()
            .all(|(_, pane)| pane.profile.as_deref() == Some("Default")));
        app.new_tab_with(Some("Work"));
        app.split_focused(Axis::Vertical);
        assert!(app
            .tab()
            .panes
            .iter()
            .all(|(_, pane)| pane.profile.as_deref() == Some("Work")));
    }

    #[test]
    fn the_menu_at_plus_opens_with_the_mouse_and_works_with_the_keyboard() {
        let mut app = app();
        app.settings.profiles.list.push(profile("Work"));
        app.settings.profiles.list.push(profile("Play"));
        assert!(app.w.profile_menu.is_none());
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        let menu = app.w.profile_menu.as_ref().expect("opened");
        assert_eq!(menu.items.len(), 3);
        assert!(menu.position.y > 0.0);
        let _ = app.view();
        // Arrows move, Enter opens a tab with the profile and closes the menu.
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        assert_eq!(app.w.profile_menu.as_ref().unwrap().highlight, Some(1));
        let _ = app.view();
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.profile_menu.is_none());
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
        // Nothing went to the shell.
        assert!(!screen(&app).contains("Work"));

        // Escape closes without a tab; so does a click outside and any other key.
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.profile_menu.is_none());
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        let _ = app.update(Message::ProfileMenu(profile_menu::Message::Close));
        assert!(app.w.profile_menu.is_none());
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        named_key(&mut app, Named::Tab, Modifiers::empty());
        assert!(app.w.profile_menu.is_none());
        assert_eq!(app.w.tabs.len(), 2);
        // A click on a row.
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        let _ = app.update(Message::ProfileMenu(profile_menu::Message::Choose(
            "Play".into(),
        )));
        assert_eq!(app.w.tabs.len(), 3);
        assert_eq!(app.focused().profile.as_deref(), Some("Play"));
        // Opening a context menu or the settings closes it.
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        app.open_settings();
        assert!(app.w.profile_menu.is_none());
    }

    #[test]
    fn the_palette_offers_a_new_tab_per_profile() {
        let mut app = app();
        app.settings.profiles.list.push(profile("Work"));
        app.settings.profiles.default = "Work".into();
        let entries = palette_entries::build(&app.palette_snapshot());
        let found: Vec<_> = entries
            .iter()
            .filter_map(|entry| match &entry.command {
                palette_entries::Command::NewTabWithProfile(name) => {
                    Some((entry.title.clone(), name.clone(), entry.hint.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            found,
            [
                ("New tab: Default".to_owned(), "Default".to_owned(), None),
                (
                    "New tab: Work".to_owned(),
                    "Work".to_owned(),
                    Some("default profile".to_owned())
                ),
            ]
        );
        let _ = app.run_palette_command(palette_entries::Command::NewTabWithProfile("Work".into()));
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.focused().profile.as_deref(), Some("Work"));
    }

    #[test]
    fn the_session_remembers_the_profile_per_pane() {
        let dir = temp_dir("profile-session");
        let file = dir.join("session.json");
        let mut app = app();
        let mut work = profile("Work");
        work.env = vec![("PTEST_RESTORED".into(), "yes_restored".into())];
        app.settings.profiles.list.push(work);
        app.new_tab_with(Some("Work"));
        let snapshot = app.snapshot();
        let leaf = |tab: &session_state::TabSnap| match &session_state::testing::tree(tab) {
            session_state::testing::Layout::Pane { profile, .. } => profile.clone(),
            _ => panic!("one pane"),
        };
        assert_eq!(leaf(&snapshot.tabs[0]), Some("Default".to_owned()));
        assert_eq!(leaf(&snapshot.tabs[1]), Some("Work".to_owned()));
        session_state::save(&file, &snapshot).unwrap();

        // The profile still exists: the pane comes back with it.
        let (mut restored, _) = App::build(
            sh(),
            None,
            config::LoadReport {
                settings: app.settings.clone(),
                notices: vec![],
            },
            Some(file.clone()),
            true,
        );
        assert_eq!(restored.w.tabs.len(), 2);
        assert_eq!(
            restored.w.tabs[1]
                .panes
                .iter()
                .next()
                .unwrap()
                .1
                .profile
                .as_deref(),
            Some("Work")
        );
        let _ = restored.update(Message::Title(titlebar::Event::SelectTab(
            restored.w.tabs[1].id,
        )));
        type_text(&mut restored, "echo \"[$PTEST_RESTORED]\"");
        enter(&mut restored);
        assert!(shows(&restored, "[yes_restored]"), "{}", screen(&restored));

        // The profile is gone: the default profile, quietly.
        let mut without = app.settings.clone();
        without.profiles.list.clear();
        let (gone, _) = App::build(
            sh(),
            None,
            config::LoadReport {
                settings: without,
                notices: vec![],
            },
            Some(file.clone()),
            true,
        );
        assert_eq!(gone.w.tabs.len(), 2);
        assert_eq!(
            gone.w.tabs[1]
                .panes
                .iter()
                .next()
                .unwrap()
                .1
                .profile
                .as_deref(),
            Some("Default")
        );
        assert!(gone.notices.is_empty(), "{:?}", gone.notices);

        // An old file (no profile field at all) starts the default profile.
        let old = r#"{"version":1,"active":0,"tabs":[{"focus":0,"layout":{"type":"pane","cwd":"/usr","name":null}}]}"#;
        std::fs::write(&file, old).unwrap();
        let mut settings = app.settings.clone();
        settings.profiles.default = "Work".into();
        let (old_app, _) = App::build(
            sh(),
            None,
            config::LoadReport {
                settings,
                notices: vec![],
            },
            Some(file.clone()),
            true,
        );
        assert_eq!(
            old_app.w.tabs[0]
                .panes
                .iter()
                .next()
                .unwrap()
                .1
                .profile
                .as_deref(),
            Some("Work")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_renamed_or_recoloured_profile_applies_to_its_open_panes() {
        let mut app = app();
        let mut work = profile("Work");
        work.scheme = Some(config::SchemeSetting::PatinaLight);
        app.settings.profiles.list.extend([work, profile("Home")]);
        colors::set_scheme(colors::Scheme::PatinaDark);
        app.new_tab_with(Some("Work"));
        let id = app.focused().id;
        let home_tab = {
            app.new_tab_with(Some("Home"));
            app.focused().id
        };
        let pane = |app: &App, id: PaneId| {
            let pane = app.pane_by_id(id).unwrap();
            (pane.profile.clone(), app.pane_scheme(pane))
        };
        // Renamed in the settings: the open pane keeps its scheme under the new name.
        let mut settings = app.settings.clone();
        settings.profiles.list[0].name = "Office".into();
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(
            pane(&app, id),
            (Some("Office".into()), Some(colors::Scheme::PatinaLight))
        );
        assert_eq!(pane(&app, home_tab).0.as_deref(), Some("Home"));
        // Another scheme: at once.
        let mut settings = app.settings.clone();
        settings.profiles.list[0].scheme = Some(config::SchemeSetting::PatinaDark);
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(pane(&app, id).1, Some(colors::Scheme::PatinaDark));
        // A split of the pane starts the renamed profile.
        let tab = app.locate(id).unwrap().0;
        app.select_tab(tab);
        app.split_focused(Axis::Vertical);
        assert_eq!(app.focused().profile.as_deref(), Some("Office"));
        // Moving profiles is no rename.
        let mut settings = app.settings.clone();
        settings.profiles.list.swap(0, 1);
        let _ = app.update(Message::settings_changed(settings));
        assert_eq!(pane(&app, id).0.as_deref(), Some("Office"));
        colors::set_scheme(colors::Scheme::PatinaDark);
    }

    #[test]
    fn a_profile_can_paint_its_pane_in_another_scheme() {
        let mut app = app();
        let mut light = profile("Light");
        light.scheme = Some(config::SchemeSetting::PatinaLight);
        let mut dark = profile("Dark");
        dark.scheme = Some(config::SchemeSetting::PatinaDark);
        let mut system = profile("Sys");
        system.scheme = Some(config::SchemeSetting::System);
        app.settings
            .profiles
            .list
            .extend([light, dark, system, profile("Plain")]);
        colors::set_scheme(colors::Scheme::PatinaDark);
        let scheme_of = |app: &mut App, name: &str| {
            app.new_tab_with(Some(name));
            app.pane_scheme(app.focused())
        };
        assert_eq!(
            scheme_of(&mut app, "Light"),
            Some(colors::Scheme::PatinaLight)
        );
        assert_eq!(
            scheme_of(&mut app, "Dark"),
            Some(colors::Scheme::PatinaDark)
        );
        assert_eq!(scheme_of(&mut app, "Plain"), None, "follows the window");
        assert_eq!(scheme_of(&mut app, "Default"), None);
        // "System" follows the window when the window follows the system.
        app.new_tab_with(Some("Sys"));
        app.settings.appearance.scheme = config::SchemeSetting::System;
        colors::set_scheme(colors::Scheme::PatinaLight);
        assert_eq!(
            app.pane_scheme(app.focused()),
            Some(colors::Scheme::PatinaLight)
        );
        colors::set_scheme(colors::Scheme::PatinaDark);
        assert_eq!(
            app.pane_scheme(app.focused()),
            Some(colors::Scheme::PatinaDark)
        );
        // A profile that was deleted leaves its panes in the window's scheme.
        app.settings.profiles.list.clear();
        assert_eq!(app.pane_scheme(app.focused()), None);
        // Every pane builds in both window schemes and scales.
        let _ = crate::view::measure_cell(14.0);
        for window in crate::schemes::BUILT_IN {
            colors::set_scheme(window);
            for scale in [70, 200] {
                theme::dim::with_ui_scale(scale, || {
                    let _ = app.view();
                });
            }
        }
        colors::set_scheme(colors::Scheme::PatinaDark);
    }

    #[test]
    fn every_built_in_scheme_applies_from_the_settings_and_the_palette() {
        let _reset = ResetScheme;
        let mut app = app();
        for scheme in schemes::BUILT_IN {
            let setting = config::SchemeSetting::from_scheme(scheme);
            let _ = app
                .run_palette_command(palette_entries::Command::SetScheme(setting.id().to_owned()));
            assert_eq!(app.settings.appearance.scheme, setting, "{}", scheme.id());
            assert_eq!(colors::scheme(), scheme);
            assert_eq!(theme::tokens().window, scheme.tokens().window);
            assert_eq!(colors::palette().background, scheme.palette().background);
            assert_eq!(app.theme().to_string(), scheme.name());
            // The same change through the settings page gives the same result.
            let mut other = crate::test_env::app();
            ctrl_comma(&mut other);
            let _ = other.update(Message::Settings(settings_ui::Message::Set(
                settings_ui::Change::Scheme(setting),
            )));
            assert_eq!(other.settings.appearance, app.settings.appearance);
        }
        // "System" is not mapped to one of the new schemes: it picks Patina Dark or Light.
        let _ = app.run_palette_command(palette_entries::Command::SetScheme("system".into()));
        assert_eq!(
            app.settings.appearance.scheme,
            config::SchemeSetting::System
        );
        assert!(
            [colors::Scheme::PatinaDark, colors::Scheme::PatinaLight].contains(&colors::scheme())
        );
        // An id that does not exist changes nothing.
        let before = app.settings.clone();
        let _ =
            app.run_palette_command(palette_entries::Command::SetScheme("no-such-scheme".into()));
        assert_eq!(app.settings, before);
    }

    #[test]
    fn a_profile_with_a_new_scheme_paints_and_answers_colour_questions_in_it() {
        let _reset = ResetScheme;
        let mut app = app();
        let mut graphite = profile("Gr");
        graphite.scheme = Some(config::SchemeSetting::from_scheme(colors::Scheme::Graphite));
        let mut contrast = profile("Hc");
        contrast.scheme = Some(config::SchemeSetting::Named(colors::Scheme::HighContrast));
        app.settings.profiles.list.extend([graphite, contrast]);
        colors::set_scheme(colors::Scheme::Paper);
        let format = |color: Rgb| format!("rgb:{:02x}/{:02x}/{:02x}", color.r, color.g, color.b);
        let overrides = alacritty_terminal::term::color::Colors::default();
        let answer =
            |palette: &colors::Palette, index| color_answer(palette, index, &overrides, &format);
        app.new_tab_with(Some("Gr"));
        let scheme = app
            .pane_scheme(app.focused())
            .expect("the profile has a scheme");
        assert_eq!(scheme, colors::Scheme::Graphite);
        // Index 256 is the foreground, 257 the background (OSC 10 and 11); 1 is ANSI red.
        let palette = colors::palette_of(scheme);
        assert_eq!(answer(palette, 257), "rgb:1a/1a/1a");
        assert_eq!(answer(palette, 256), "rgb:e4/e4/e4");
        assert_eq!(answer(palette, 1), "rgb:ff/7b/72");
        app.new_tab_with(Some("Hc"));
        let palette = colors::palette_of(app.pane_scheme(app.focused()).unwrap());
        assert_eq!(answer(palette, 257), "rgb:00/00/00");
        assert_eq!(answer(palette, 256), "rgb:ff/ff/ff");
        // A pane without a scheme of its own is answered in the window's scheme.
        app.new_tab_with(Some("Default"));
        assert_eq!(app.pane_scheme(app.focused()), None);
        assert_eq!(answer(colors::palette(), 257), "rgb:f6/f6/f6", "Paper");
        // The program's own colour settings (OSC 4/11) still win.
        let mut changed = alacritty_terminal::term::color::Colors::default();
        changed[257] = Some(Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(
            color_answer(palette, 257, &changed, &format),
            "rgb:01/02/03"
        );
        // Every pane view builds with every window scheme and a profile scheme.
        for window in schemes::BUILT_IN {
            colors::set_scheme(window);
            let _ = app.view();
        }
    }

    #[test]
    fn a_custom_scheme_follows_its_file_while_it_is_selected() {
        let _reset = ResetScheme;
        let dir = temp_dir("themes-hot");
        let config_file = dir.join("patina").join("config.toml");
        let themes = dir.join("patina").join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        let theme_file = themes.join("mine.toml");
        std::fs::write(&theme_file, "name = \"Mine\"\nextends = \"graphite\"\n").unwrap();
        std::fs::write(
            &config_file,
            "version = 1\n[[profile]]\nname = \"Mine profile\"\nscheme = \"custom:mine\"\n",
        )
        .unwrap();
        std::fs::write(
            config_file.with_file_name("settings.toml"),
            "[appearance]\nscheme = \"custom:mine\"\n",
        )
        .unwrap();
        // Like startup: the scheme files first, then the settings that refer to them.
        assert!(themefile::reload(Some(&themes)).is_empty());
        let report = config::load_from(&config_file);
        assert!(report.notices.is_empty(), "{:?}", report.notices);
        let (mut app, _) = App::build(sh(), Some(config_file.clone()), report, None, true);
        assert_eq!(colors::scheme().name(), "Mine");
        assert_eq!(
            colors::scheme().tokens().window,
            colors::Scheme::Graphite.tokens().window
        );
        assert!(app.settings.profiles.list[0].scheme.is_some());
        assert_eq!(app.themes_dir.path.as_deref(), Some(themes.as_path()));
        // Nothing changed: nothing happens (no new notice, same handle).
        let before = colors::scheme();
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(colors::scheme(), before);
        assert!(app.notices.is_empty());
        // The file is edited: the new colours apply at once, in the settings and the profile.
        std::fs::write(
            &theme_file,
            "name = \"Mine\"\nextends = \"graphite\"\n[colors]\naccent = \"#ff0000\"\n",
        )
        .unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_ne!(colors::scheme(), before);
        assert_eq!(theme::tokens().verdigris, iced::Color::from_rgb8(255, 0, 0));
        assert_eq!(
            app.settings.appearance.scheme.scheme(),
            Some(colors::scheme())
        );
        assert_eq!(
            app.settings.profiles.list[0]
                .scheme
                .and_then(|s| s.scheme()),
            Some(colors::scheme())
        );
        // A broken value: reported, the rest still applies.
        std::fs::write(
            &theme_file,
            "name = \"Mine\"\nextends = \"graphite\"\n[colors]\naccent = \"red\"\n",
        )
        .unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(colors::scheme().name(), "Mine");
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("mine.toml") && notice.contains("accent")),
            "{:?}",
            app.notices
        );
        // The file is removed while its scheme is selected: it looks like Patina Dark meanwhile, but the id stays
        // in the settings and the profile (a save must not turn it into patina-dark), and a notice says so.
        app.notices.clear();
        std::fs::remove_file(&theme_file).unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(colors::scheme().id(), "custom:mine");
        assert_eq!(
            colors::scheme().tokens(),
            colors::Scheme::PatinaDark.tokens()
        );
        assert_eq!(app.settings.appearance.scheme.id(), "custom:mine");
        assert_eq!(
            app.settings.profiles.list[0]
                .scheme
                .map(config::SchemeSetting::id),
            Some("custom:mine")
        );
        assert!(
            app.notices.iter().any(|notice| notice.contains("Mine")),
            "{:?}",
            app.notices
        );
        // Polling again does not repeat the notice; the saved file still names the scheme.
        app.notices.clear();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        assert!(config::serialize(&app.settings).contains("scheme = \"custom:mine\""));
        // The file is back (the same text as before): the real scheme is in use again.
        std::fs::write(
            &theme_file,
            "name = \"Mine\"\nextends = \"graphite\"\n[colors]\naccent = \"#ff0000\"\n",
        )
        .unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(theme::tokens().verdigris, iced::Color::from_rgb8(255, 0, 0));
        assert_eq!(
            app.settings.appearance.scheme.scheme(),
            Some(colors::scheme())
        );
        // And gone again, for the rest of the test.
        std::fs::remove_file(&theme_file).unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        // A new file shows up in the registry (and so in the settings and the palette).
        std::fs::write(
            themes.join("second.toml"),
            "name = \"Second\"\nlight = true\n",
        )
        .unwrap();
        app.themes_dir.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert!(schemes::find("custom:second").is_some_and(|scheme| scheme.light()));
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(entries.iter().any(
            |entry| entry.id == "scheme:custom:second" && entry.title == "Color scheme: Second"
        ));
        let _ =
            app.run_palette_command(palette_entries::Command::SetScheme("custom:second".into()));
        assert_eq!(colors::scheme().id(), "custom:second");
        schemes::set_custom(Vec::new());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profiles_changed_in_the_config_file_apply_to_new_tabs() {
        let dir = temp_dir("profile-reload");
        let path = dir.join("patina").join("config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            "version = 1\n[[profile]]\nname = \"A\"\nenv = [\"PTEST_R=one\"]\n",
        )
        .unwrap();
        let report = config::load_from(&path);
        let (mut app, _) = App::build(sh(), Some(path.clone()), report, None, true);
        assert_eq!(app.settings.profiles.list.len(), 1);
        // Edited by hand: another profile, a default, a broken entry.
        std::fs::write(
            &path,
            "version = 1\n[general]\ndefault_profile = \"B\"\n[[profile]]\nname = \"A\"\n[[profile]]\nname = \"B\"\nenv = [\"PTEST_R=two\"]\n[[profile]]\nbroken\n",
        )
        .unwrap();
        app.config_file.stamp = None;
        app.reload_settings();
        assert_eq!(app.settings.profiles.list.len(), 2);
        assert_eq!(app.settings.profiles.default, "B");
        assert!(!app.notices.is_empty(), "the broken entry is reported");
        chord(&mut app, "T");
        assert_eq!(app.focused().profile.as_deref(), Some("B"));
        type_text(&mut app, "echo \"[$PTEST_R]\"");
        enter(&mut app);
        assert!(shows(&app, "[two]"), "{}", screen(&app));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ----- Snippets -----

    fn snip(app: &mut App, name: &str, text: &str, enter: bool) {
        app.settings.snippets.list.push(snippets::Snippet {
            name: name.into(),
            description: String::new(),
            text: text.into(),
            enter,
            scope: Default::default(),
        });
    }

    fn insert(app: &mut App, name: &str) -> Task<Message> {
        app.run_palette_command(palette_entries::Command::InsertSnippet(name.to_owned()))
    }

    #[test]
    fn a_snippet_is_inserted_like_a_paste_and_runs_only_with_enter() {
        let mut app = app();
        let id = app.focused().id;
        snip(&mut app, "Calc", "echo sn-$((6*7))", true);
        let _ = insert(&mut app, "Calc");
        assert!(app.w.snippet_card.is_none(), "no placeholders: no card");
        assert!(wait_for(&app, "sn-42"), "{}", screen(&app));
        // Without "send Enter" the text only lands on the shell's line.
        snip(&mut app, "Typed", "echo ty-$((5*5))", false);
        let _ = insert(&mut app, "Typed");
        assert!(stays_silent(&app, &[id], "ty-25"));
        assert_eq!(app.focused().line.line(), "echo ty-$((5*5))");
        enter(&mut app);
        assert!(wait_for(&app, "ty-25"), "{}", screen(&app));
        // A name that is gone (or never was) inserts nothing and does not crash.
        let _ = insert(&mut app, "No such snippet");
        assert!(
            app.w.snippet_card.is_none()
                && app.w.pending_run.is_none()
                && app.w.pending_paste.is_none()
        );
    }

    #[test]
    fn the_exact_bytes_of_a_snippet_reach_the_program() {
        use alacritty_terminal::term::TermMode;
        let wait_mode = |app: &App, on: bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while Instant::now() < end {
                if app
                    .focused()
                    .session
                    .mode()
                    .contains(TermMode::BRACKETED_PASTE)
                    == on
                {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        // Without bracketed paste: line breaks become carriage returns, Enter follows.
        let mut app = app();
        type_text(&mut app, "stty -icanon -echo -icrnl; cat -v");
        enter(&mut app);
        std::thread::sleep(Duration::from_millis(300));
        snip(&mut app, "Multi", "one\ntwo", true);
        let _ = insert(&mut app, "Multi");
        assert!(wait_for(&app, "one^Mtwo^M"), "{}", screen(&app));

        // With bracketed paste: the text is wrapped, Enter follows outside of the markers.
        let mut app = crate::tests::app();
        type_text(
            &mut app,
            "printf '\\033[?2004h'; stty -icanon -echo -icrnl; cat -v",
        );
        enter(&mut app);
        assert!(wait_mode(&app, true), "{}", screen(&app));
        std::thread::sleep(Duration::from_millis(200));
        snip(&mut app, "Multi", "one\ntwo", true);
        let _ = insert(&mut app, "Multi");
        assert!(wait_for(&app, "two^[[201~^M"), "{}", screen(&app));
        assert!(screen(&app).contains("^[[200~one"), "{}", screen(&app));
        // Escape characters in the text never get through (they cannot end the paste early).
        snip(&mut app, "Sneaky", "a\u{1b}[201~b", false);
        // A snippet's text is cleaned again when it is sent, whatever it holds.
        let _ = app.snippet_send(
            app.settings.snippets.get("Sneaky").unwrap().text.clone(),
            false,
        );
        assert!(wait_for(&app, "^[[200~a[201~b^[[201~"), "{}", screen(&app));
        assert!(!screen(&app).contains("^[[201~b"), "{}", screen(&app));
    }

    #[test]
    fn a_snippet_into_a_live_pane_asks_like_typed_commands_and_cancel_writes_nothing() {
        let mut app = app();
        let id = app.focused().id;
        make_live(&mut app, id, "web-live-1");
        snip(
            &mut app,
            "Danger",
            "echo lv-$((3*9)); rm -rf /tmp/patina-guard-none",
            true,
        );
        let _ = insert(&mut app, "Danger");
        let pending = app.w.pending_run.clone().expect("asks first");
        assert_eq!(pending.origin, Origin::Snippet(id, true));
        assert_eq!(pending.warning.rule, "rm -rf");
        assert_eq!(pending.warning.hosts, ["web-live-1"]);
        assert_eq!(
            pending.bytes,
            b"echo lv-$((3*9)); rm -rf /tmp/patina-guard-none"
        );
        assert_eq!(
            guard::paste_note(&pending),
            None,
            "a single pane needs no paste question"
        );
        // Nothing reached the shell: not the text, not the Enter, nothing in the line buffer.
        assert!(stays_silent(&app, &[id], "lv-27"));
        assert_eq!(app.focused().line.line(), "");
        // Cancel (the default) drops all of it.
        enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(stays_silent(&app, &[id], "lv-27"));
        assert_eq!(app.focused().line.line(), "");
        // Asked again; Ctrl+Enter confirms and exactly the final text runs.
        let _ = insert(&mut app, "Danger");
        assert!(app.w.pending_run.is_some());
        ctrl_enter(&mut app);
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, "lv-27"), "{}", screen(&app));

        // Only inserted (no Enter, one line): nothing runs, so nothing asks; the Enter you press later does.
        snip(&mut app, "Later", "rm -rf /tmp/patina-guard-none", false);
        let _ = insert(&mut app, "Later");
        assert!(app.w.pending_run.is_none());
        assert_eq!(app.focused().line.line(), "rm -rf /tmp/patina-guard-none");
        enter(&mut app);
        assert!(
            app.w.pending_run.is_some(),
            "the Enter that runs it is held back as always"
        );
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        ctrl_c(&mut app);
        // A line break in the text runs what comes before it: that asks.
        snip(
            &mut app,
            "Lines",
            "rm -rf /tmp/patina-guard-none\necho z",
            false,
        );
        let _ = insert(&mut app, "Lines");
        assert!(app.w.pending_run.is_some());
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert_eq!(app.focused().line.line(), "");
        // A pane that is not live never asks; a harmless snippet never asks.
        snip(&mut app, "Fine", "echo fine-$((4*4))", true);
        let _ = insert(&mut app, "Fine");
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, "fine-16"), "{}", screen(&app));
        app.focused_mut().live = false;
        app.focused_mut().host = None;
        let _ = insert(&mut app, "Danger");
        assert!(app.w.pending_run.is_none());
        assert!(wait_for(&app, "lv-27"));
        // An empty rule list never asks either.
        make_live(&mut app, id, "web-live-1");
        app.settings.broadcast.confirm_commands.clear();
        let _ = insert(&mut app, "Danger");
        assert!(app.w.pending_run.is_none());
    }

    #[test]
    fn a_snippet_through_broadcast_reaches_all_members_only_after_the_confirmation() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        // Several lines into several panes: the paste question, nothing written meanwhile.
        snip(
            &mut app,
            "Two",
            "echo b1-$((2*2))\necho b2-$((3*3))\n",
            false,
        );
        let _ = insert(&mut app, "Two");
        let pending = app.w.pending_paste.clone().expect("asks first");
        assert_eq!((pending.panes(), pending.snippet), (3, Some(false)));
        assert_eq!(
            crate::modules::broadcast::ring::question(&pending),
            "Paste 2 lines into 3 panes?"
        );
        assert!(stays_silent(&app, &ids, "b2-9"));
        let _ = app.update(press(Key::Named(Named::Escape), Modifiers::empty(), None));
        assert!(app.w.pending_paste.is_none());
        assert!(
            stays_silent(&app, &ids, "b2-9"),
            "cancelled: nothing was written"
        );
        assert!(ids
            .iter()
            .all(|id| app.pane_by_id(*id).unwrap().line.line().is_empty()));
        // Asked again; Enter confirms: every member gets it.
        let _ = insert(&mut app, "Two");
        assert!(app.w.pending_paste.is_some());
        enter(&mut app);
        assert!(app.w.pending_paste.is_none());
        assert!(
            wait_for_all(&app, &ids, "b2-9"),
            "{}",
            pane_screen(&app, ids[0])
        );
        assert!(ids.iter().all(|id| pane_has_output(&app, *id, "b1-4")));

        // One line with "send Enter" runs in all panes: it asks like a multi-line paste.
        snip(&mut app, "Run", "echo b3-$((7*7))", true);
        let _ = insert(&mut app, "Run");
        let pending = app.w.pending_paste.clone().expect("asks first");
        assert_eq!(
            crate::modules::broadcast::ring::question(&pending),
            "Paste 1 line into 3 panes?"
        );
        assert!(stays_silent(&app, &ids, "b3-49"));
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::CancelPaste,
        ));
        assert!(stays_silent(&app, &ids, "b3-49"));
        let _ = insert(&mut app, "Run");
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::ConfirmPaste,
        ));
        assert!(wait_for_all(&app, &ids, "b3-49"));

        // One line without Enter is only inserted everywhere, without a question.
        snip(&mut app, "Plain", "echo b4-$((8*8))", false);
        let _ = insert(&mut app, "Plain");
        assert!(app.w.pending_paste.is_none());
        assert!(ids
            .iter()
            .all(|id| app.pane_by_id(*id).unwrap().line.line() == "echo b4-$((8*8))"));
        ctrl_c(&mut app);

        // A dangerous command with a live member: one dialog covers both questions.
        make_live(&mut app, ids[1], "db-live-2");
        snip(&mut app, "Danger", "rm -rf /tmp/patina-guard-none", true);
        let _ = insert(&mut app, "Danger");
        assert!(app.w.pending_paste.is_none(), "one dialog, not two");
        let pending = app.w.pending_run.clone().expect("asks first");
        assert_eq!(pending.warning.hosts, ["db-live-2"]);
        assert_eq!(pending.targets, ids);
        assert_eq!(
            guard::paste_note(&pending).as_deref(),
            Some("Paste 1 line into 3 panes?")
        );
        let _ = app.update(Message::Guard(guard::Msg::Cancel));
        assert!(app.pane_by_id(ids[0]).unwrap().line.line().is_empty());
    }

    #[test]
    fn a_snippet_without_broadcast_reaches_only_the_focused_pane() {
        let mut app = app_with_group(3, false);
        let ids = tab_panes(&app, 1);
        snip(&mut app, "Run", "echo nb-$((9*9))\necho nb2", true);
        let _ = insert(&mut app, "Run");
        assert!(app.w.pending_paste.is_none(), "one target: a plain paste");
        assert!(wait_for_all(&app, &ids[..1], "nb2"));
        assert!(stays_silent(&app, &ids[1..], "nb2"));
        // An excluded pane in a broadcasting tab talks to itself only.
        toggle_broadcast(&mut app);
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[0]),
        ));
        snip(&mut app, "Solo", "echo ex-$((1+1))", true);
        let _ = insert(&mut app, "Solo");
        assert!(app.w.pending_paste.is_none());
        assert!(wait_for_all(&app, &ids[..1], "ex-2"));
        assert!(stays_silent(&app, &ids[1..], "ex-2"));
    }

    fn web_only(app: &mut App, name: &str, text: &str) {
        snip(app, name, text, true);
        if let Some(snippet) = app.settings.snippets.list.last_mut() {
            snippet.scope.hosts = vec!["web-*".into()];
        }
    }

    fn palette_titles(app: &App) -> Vec<String> {
        let state = app.w.palette.as_ref().expect("the palette is open");
        (0..)
            .map_while(|i| state.entry_at(i))
            .map(|entry| entry.title.clone())
            .collect()
    }

    #[test]
    fn a_snippet_for_other_hosts_asks_before_it_is_inserted() {
        let mut app = app();
        let id = app.focused().id;
        web_only(&mut app, "Web", "echo sc-$((3*3))");
        let _ = insert(&mut app, "Web");
        let pending = app.w.snippet_scope_confirm.clone().expect("asks first");
        assert_eq!(pending.misses, [format!("#{id}")]);
        assert_eq!((pending.total, pending.scope.as_str()), (1, "web-*"));
        assert_eq!(
            snippet_scope::question(&pending),
            "“Web” is meant for other panes. Insert anyway?"
        );
        assert!(app.dialog_open());
        let _ = snippet_scope::dialog(&pending, 1.0, Some(0));
        // Modal: typing and pasting reach nothing; Enter cancels.
        type_text(&mut app, "zz");
        let _ = app.update(Message::Paste(Some("echo pasted\n".into())));
        assert_eq!(app.focused().line.line(), "");
        enter(&mut app);
        assert!(app.w.snippet_scope_confirm.is_none());
        assert!(stays_silent(&app, &[id], "sc-9"));
        // Escape cancels too; "Insert anyway" inserts.
        let _ = insert(&mut app, "Web");
        escape(&mut app);
        assert!(app.w.snippet_scope_confirm.is_none());
        let _ = insert(&mut app, "Web");
        let _ = app.update(Message::SnippetScope(snippet_scope::Msg::Insert));
        assert!(app.w.snippet_scope_confirm.is_none());
        assert!(wait_for(&app, "sc-9"), "{}", screen(&app));
        // In a pane connected to a matching host it is inserted at once.
        app.pane_mut(id).unwrap().host = Some("web-01".into());
        let _ = insert(&mut app, "Web");
        assert!(app.w.snippet_scope_confirm.is_none());
        // A profile or "local" scope fits the local shell pane.
        app.pane_mut(id).unwrap().host = None;
        app.pane_mut(id).unwrap().profile = Some("Work".into());
        snip(&mut app, "Mine", "echo pr-$((2*4))", true);
        app.settings
            .snippets
            .list
            .last_mut()
            .unwrap()
            .scope
            .profiles = vec!["WORK".into()];
        let _ = insert(&mut app, "Mine");
        assert!(app.w.snippet_scope_confirm.is_none());
        assert!(wait_for(&app, "pr-8"), "{}", screen(&app));
        snip(&mut app, "Here", "true", false);
        app.settings.snippets.list.last_mut().unwrap().scope.local = true;
        let _ = insert(&mut app, "Here");
        assert!(app.w.snippet_scope_confirm.is_none());
        // The question goes along with a snippet that is gone by the answer.
        let _ = insert(&mut app, "Web");
        assert!(app.w.snippet_scope_confirm.is_some());
        app.settings.snippets.list.clear();
        let _ = app.update(Message::SnippetScope(snippet_scope::Msg::Insert));
        assert!(app.w.snippet_scope_confirm.is_none() && app.w.snippet_card.is_none());
    }

    #[test]
    fn insert_anyway_still_meets_the_live_host_guard() {
        let mut app = app();
        let id = app.focused().id;
        make_live(&mut app, id, "db-live-01");
        web_only(&mut app, "Wipe", "rm -rf /tmp/patina-scope-none");
        let _ = insert(&mut app, "Wipe");
        assert_eq!(
            app.w
                .snippet_scope_confirm
                .as_ref()
                .map(|p| p.misses.clone()),
            Some(vec!["db-live-01".to_owned()])
        );
        let _ = app.update(Message::SnippetScope(snippet_scope::Msg::Insert));
        assert!(app.w.pending_run.is_some(), "the live guard asks as well");
    }

    #[test]
    fn the_palette_hides_snippets_for_other_panes_until_asked() {
        let mut app = app();
        snip(&mut app, "Everywhere", "ls", false);
        web_only(&mut app, "Web", "ls");
        let _ = app.open_snippets();
        assert_eq!(
            palette_titles(&app),
            ["Everywhere", "Show hidden snippets (1)"]
        );
        let _ = app.palette_run(1);
        assert!(app.w.snippets_show_hidden);
        assert!(app.w.palette.is_some(), "the palette stays open");
        assert_eq!(
            palette_titles(&app),
            ["Everywhere", "Web", "Hide snippets for other panes"]
        );
        let state = app.w.palette.as_ref().unwrap();
        assert!(state.entry_at(1).unwrap().dimmed);
        assert!(!app
            .palette_mru
            .ids()
            .iter()
            .any(|id| id.starts_with("snippets:")));
        // Running the dimmed one asks first.
        let _ = app.palette_run(1);
        assert!(app.w.palette.is_none() && app.w.snippet_scope_confirm.is_some());
        let _ = app.update(Message::SnippetScope(snippet_scope::Msg::Cancel));
        // Every opening starts with them hidden again.
        let _ = app.open_palette(None);
        assert!(!app.w.snippets_show_hidden);
        assert!(palette_titles(&app).contains(&"Show hidden snippets (1)".to_owned()));
        app.w.palette = None;
        // In a web pane it is offered as usual.
        let id = app.focused().id;
        app.pane_mut(id).unwrap().host = Some("web-7".into());
        let _ = app.open_snippets();
        let mut titles = palette_titles(&app);
        titles.sort();
        assert_eq!(
            titles,
            ["Everywhere", "Web"],
            "no hidden row (Web was used: first)"
        );
    }

    #[test]
    fn with_broadcast_a_snippet_must_fit_every_participating_pane() {
        let mut app = app_with_group(3, true);
        let ids = tab_panes(&app, 1);
        for (index, host) in ["web-1", "web-2", "db-1"].iter().enumerate() {
            app.pane_mut(ids[index]).unwrap().host = Some((*host).to_owned());
            app.pane_mut(ids[index]).unwrap().live = false;
        }
        web_only(&mut app, "Web", "echo bc-$((1+2))");
        let _ = insert(&mut app, "Web");
        let pending = app
            .w
            .snippet_scope_confirm
            .clone()
            .expect("one pane does not fit");
        assert_eq!(
            (pending.misses.clone(), pending.total),
            (vec!["db-1".to_owned()], 3)
        );
        assert_eq!(
            snippet_scope::question(&pending),
            "“Web” does not fit 1 of the 3 panes. Insert anyway?"
        );
        let _ = app.update(Message::SnippetScope(snippet_scope::Msg::Cancel));
        let snapshot = app.palette_snapshot();
        let info = snapshot.snippets.iter().find(|s| s.name == "Web").unwrap();
        assert_eq!(
            (info.misses.clone(), info.panes),
            (vec!["db-1".to_owned()], 3)
        );
        // Left out of the broadcast, the db pane no longer counts.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[2]),
        ));
        let _ = insert(&mut app, "Web");
        assert!(app.w.snippet_scope_confirm.is_none());
        // Two panes with Enter: the usual question of a paste follows.
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::ConfirmPaste,
        ));
        assert!(wait_for_all(&app, &ids[..2], "bc-3"));
        // A group scope fits all of them.
        snip(&mut app, "Group", "true", false);
        app.settings
            .snippets
            .list
            .last_mut()
            .unwrap()
            .scope
            .host_lists = vec!["dns live".into()];
        let _ = app.update(Message::Broadcast(
            crate::modules::broadcast::ring::Msg::TogglePane(ids[2]),
        ));
        let _ = insert(&mut app, "Group");
        assert!(app.w.snippet_scope_confirm.is_none());
    }

    #[test]
    fn the_settings_know_the_focused_pane_for_the_preview() {
        let mut app = app();
        let id = app.focused().id;
        app.pane_mut(id).unwrap().host = Some("web-3".into());
        app.open_settings();
        let context = app
            .settings_dialog
            .as_ref()
            .and_then(|dialog| dialog.snippets.context.clone())
            .expect("set when the dialog opens");
        assert_eq!(context.label, "web-3");
        assert_eq!(context.target.hosts, ["web-3"]);
    }

    #[test]
    fn placeholders_are_asked_for_in_a_card_that_is_modal_and_remembers_values() {
        let mut app = app();
        let id = app.focused().id;
        snip(&mut app, "Say", "echo {{what}}-{{what}}-{{n}}", true);
        let _ = insert(&mut app, "Say");
        let card = app.w.snippet_card.as_ref().expect("the card asks first");
        assert_eq!(
            card.fields
                .iter()
                .map(|field| field.name.as_str())
                .collect::<Vec<_>>(),
            ["what", "n"]
        );
        // Nothing reaches the shell while it is open: not typed text, not a paste.
        type_text(&mut app, "zz");
        let _ = app.update(Message::Paste(Some("echo pasted-$((1+1))\n".into())));
        assert_eq!(app.focused().line.line(), "");
        // Escape cancels and writes nothing; values typed but not inserted are not remembered.
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "gone".into(),
        )));
        escape(&mut app);
        assert!(app.w.snippet_card.is_none() && app.snippet_values.is_empty());
        assert!(stays_silent(&app, &[id], "gone-gone-1"));
        // Fill in, insert with Ctrl+Enter.
        let _ = insert(&mut app, "Say");
        assert!(app
            .w
            .snippet_card
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .all(|field| field.value.is_empty()));
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "a".into(),
        )));
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            1,
            "7".into(),
        )));
        let _ = app.update(press(Key::Named(Named::Enter), Modifiers::CTRL, None));
        assert!(app.w.snippet_card.is_none());
        assert!(wait_for(&app, "a-a-7"), "{}", screen(&app));
        // The values are remembered (in memory) for the next use.
        let _ = insert(&mut app, "Say");
        let values: Vec<&str> = app
            .w
            .snippet_card
            .as_ref()
            .unwrap()
            .fields
            .iter()
            .map(|field| field.value.as_str())
            .collect();
        assert_eq!(values, ["a", "7"]);
        // Enter from a field (the field reports it as a message) inserts as well.
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "b".into(),
        )));
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Insert));
        assert!(wait_for(&app, "b-b-7"), "{}", screen(&app));
        // A snippet that is deleted or renamed in the settings forgets its values.
        app.settings.snippets.list.clear();
        app.snippets_changed();
        assert!(app.snippet_values.is_empty());
    }

    #[test]
    fn the_snippet_card_keeps_its_values_under_a_close_question() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let id = app.focused().id;
        snip(&mut app, "Say", "echo {{what}}", true);
        let _ = insert(&mut app, "Say");
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "kept".into(),
        )));
        let typed = |app: &App| {
            app.w
                .snippet_card
                .as_ref()
                .map(|card| card.fields[0].value.clone())
        };
        assert_eq!(typed(&app), Some("kept".to_owned()));
        // The window is to close: the question comes over the card, which keeps its values.
        let _ = app.update(Message::CloseRequested);
        assert!(app.w.pending_close.is_some());
        assert_eq!(typed(&app), Some("kept".to_owned()));
        let _ = app.view();
        // The covered card takes nothing meanwhile; Escape answers the question only.
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "lost".into(),
        )));
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Insert));
        escape(&mut app);
        assert!(app.w.pending_close.is_none());
        assert_eq!(typed(&app), Some("kept".to_owned()));
        assert!(stays_silent(&app, &[id], "lost"));
        // Inserting afterwards goes to the pane the card was opened for.
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Insert));
        assert!(app.w.snippet_card.is_none());
        assert!(wait_for(&app, "kept"), "{}", screen(&app));
    }

    #[test]
    fn the_snippet_card_never_inserts_into_another_pane_than_it_was_opened_for() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        let old = app.focused().id;
        snip(&mut app, "Say", "echo sn-{{what}}", true);
        let _ = insert(&mut app, "Say");
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "elsewhere".into(),
        )));
        // The shell of the protected tab ends: closing the tab keeps the card, but its pane
        // is gone, so the snippet goes nowhere.
        let _ = app.update(Message::Term(old, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(old, TermEvent::Exit(None)));
        assert!(app.w.pending_close.is_some());
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert_eq!(tab_ids(&app), vec![ids[0]]);
        assert!(app.w.snippet_card.is_some());
        let now = app.focused().id;
        assert_ne!(now, old);
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Insert));
        assert!(app.w.snippet_card.is_none());
        assert!(app
            .w
            .toast
            .as_ref()
            .is_some_and(|toast| toast.text.contains("no longer has the focus")));
        assert!(stays_silent(&app, &[now], "sn-elsewhere"));
    }

    #[test]
    fn a_placeholder_value_cannot_add_a_command_not_even_into_a_live_pane() {
        let mut app = app();
        let id = app.focused().id;
        make_live(&mut app, id, "web-live-1");
        snip(&mut app, "Say", "echo {{v}}", true);
        let _ = insert(&mut app, "Say");
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Input(
            0,
            "x\nrm -rf /tmp/patina-guard-none\r\u{1b}[2J".into(),
        )));
        assert!(app.w.snippet_card.as_ref().unwrap().fields[0].cleaned);
        let _ = app.update(Message::SnippetCard(snippet_card::Msg::Insert));
        // One line, one command (echo): nothing to ask about, and it ran once.
        assert!(app.w.pending_run.is_none());
        assert!(
            wait_for(&app, "xrm -rf /tmp/patina-guard-none[2J"),
            "{}",
            screen(&app)
        );
    }

    #[test]
    fn the_snippet_list_opens_from_the_menu_and_the_shortcut_and_needs_snippets() {
        let mut app = app();
        // No snippets yet: the page where the first one is made.
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::OpenSnippets)));
        assert_eq!(
            app.settings_dialog.as_ref().map(|dialog| dialog.category),
            Some(settings_ui::Category::Snippets)
        );
        app.settings_dialog = None;
        // With snippets: the palette with the snippets alone.
        snip(&mut app, "Disk usage", "df -h", false);
        snip(&mut app, "Copy", "scp {{f}} x:", false);
        let _ = app.update(Message::Menu(menu::Message::Choose(Action::OpenSnippets)));
        let titles = |app: &App| {
            let palette = app.w.palette.as_ref().expect("open");
            (0..palette.rows().len())
                .filter_map(|index| palette.entry_at(index))
                .map(|entry| entry.title.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(&app), ["Disk usage", "Copy"]);
        // Escape closes; the shortcut opens it again.
        escape(&mut app);
        assert!(app.w.palette.is_none());
        chord(&mut app, "S");
        assert_eq!(titles(&app), ["Disk usage", "Copy"]);
        // Down, Enter: the second snippet has a placeholder, so its card opens.
        named_key(&mut app, Named::ArrowDown, Modifiers::empty());
        enter(&mut app);
        assert!(app.w.palette.is_none());
        assert_eq!(
            app.w
                .snippet_card
                .as_ref()
                .map(|card| card.snippet.name.as_str()),
            Some("Copy")
        );
        // It is the palette's recent list that remembers it.
        escape(&mut app);
        chord(&mut app, "P");
        let first = app
            .w
            .palette
            .as_ref()
            .unwrap()
            .entry_at(0)
            .unwrap()
            .command
            .clone();
        assert_eq!(
            first,
            palette_entries::Command::InsertSnippet("Copy".into())
        );
        escape(&mut app);
        // The ordinary palette lists the snippets among the rest.
        chord(&mut app, "P");
        let _ = app.update(Message::Palette(palette::Msg::Query("disk".into())));
        assert_eq!(
            app.w.palette.as_ref().unwrap().entry_at(0).unwrap().command,
            palette_entries::Command::InsertSnippet("Disk usage".into())
        );
    }

    #[test]
    fn the_snippet_overlays_build_in_every_scheme_scales_and_languages() {
        use crate::colors::{self, Scheme};
        let _ = crate::view::measure_cell(14.0);
        for language in [i18n::Lang::En, i18n::Lang::De] {
            i18n::set_language(language);
            for scheme in crate::schemes::BUILT_IN {
                colors::set_scheme(scheme);
                for scale in [70, 200] {
                    theme::dim::with_ui_scale(scale, || {
                        let mut app = app();
                        snip(&mut app, "Say", "echo {{a}} {{b}}\nsecond", true);
                        let _ = insert(&mut app, "Say");
                        let _ = app.view();
                        app.w.snippet_card = None;
                        let _ = app.open_snippets();
                        let _ = app.view();
                    });
                }
            }
        }
        colors::set_scheme(Scheme::PatinaDark);
        i18n::set_language(i18n::Lang::En);
    }

    const TWO_SNIPPETS: &str = "[[snippet]]\nname = \"Disk\"\ntext = \"df -h\"\n\n[[snippet]]\nname = \"Say\"\ntext = \"echo {{x}}\"\nenter = true\n";

    #[cfg(unix)]
    fn mode_of(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn rules_are_read_at_start_saved_privately_and_hand_edits_are_picked_up() {
        let dir = temp_dir("rules-files");
        let folder = dir.join("patina");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("rules.toml");
        let rule = |name: &str| {
            format!(
                "[[rule]]\nname = \"{name}\"\ntrigger = \"output\"\npattern = \"full\"\naction = \"notice\"\nmessage = \"Disk full\"\n"
            )
        };
        // A broken rule at start: kept but off, one notice, no crash.
        std::fs::write(
            &file,
            format!(
                "{}\n{}action = \"jump\"\n",
                rule("Disk"),
                rule("Odd").replace("action = \"notice\"\n", "")
            ),
        )
        .unwrap();
        let mut app = app_with_config(&dir);
        assert_eq!(app.rules_file.path.as_deref(), Some(file.as_path()));
        let list = &app.settings.rules.list;
        assert_eq!(list.len(), 2);
        assert!(list[0].enabled && !list[1].enabled);
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        assert!(app.notices[0].contains("Odd") && app.notices[0].contains("jump"));
        let _ = app.update(Message::NoticesDismiss);
        // Editing in the settings writes rules.toml (0600), not config.toml.
        let mut changed = app.settings.clone();
        changed.rules.list[1].action = "notice".into();
        changed.rules.list.truncate(1);
        let _ = app.update(Message::settings_changed(changed));
        assert!(!folder.join("config.toml").exists());
        assert_eq!(mode_of(&file), 0o600);
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("name = \"Disk\"") && !written.contains("Odd"));
        // The file had no format version yet: the old one is kept next to it, with a notice.
        assert!(folder.join("rules.toml.format-0.bak").exists());
        assert!(
            app.notices
                .iter()
                .any(|notice| notice.contains("rules.toml now uses")),
            "{:?}",
            app.notices
        );
        let _ = app.update(Message::NoticesDismiss);
        // Our own write is not reloaded as an outside change.
        let before = app.settings.clone();
        app.reload_rules();
        assert_eq!(app.settings, before);
        // A hand edit is picked up by the poll.
        std::fs::write(&file, rule("By hand")).unwrap();
        app.rules_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.rules.list[0].name, "By hand");
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        // A reload of config.toml leaves the rules alone.
        std::fs::write(
            folder.join("settings.toml"),
            "[appearance]\nfont_size = 16.0\n",
        )
        .unwrap();
        app.config_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.appearance.font_size, 16.0);
        assert_eq!(app.settings.rules.list[0].name, "By hand");
    }

    #[test]
    fn snippets_are_read_at_start_saved_privately_and_hand_edits_are_picked_up() {
        let dir = temp_dir("snippets-files");
        let folder = dir.join("patina");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("snippets.toml");
        // A file with a broken entry at start: the good one is there, one notice, no crash.
        std::fs::write(
            &file,
            format!("{TWO_SNIPPETS}\n[[snippet]]\nname = \"\"\ntext = \"x\"\n"),
        )
        .unwrap();
        let mut app = app_with_config(&dir);
        assert_eq!(app.snippets_file.path.as_deref(), Some(file.as_path()));
        assert_eq!(app.settings.snippets.list.len(), 2);
        assert_eq!(app.notices.len(), 1, "{:?}", app.notices);
        assert!(
            !app.notices[0].contains("df -h"),
            "a notice never shows a snippet"
        );
        let _ = app.update(Message::NoticesDismiss);

        // Editing in the settings writes snippets.toml (0600), not config.toml.
        let mut changed = app.settings.clone();
        changed.snippets.list.push(snippets::Snippet {
            name: "New".into(),
            description: "d".into(),
            text: "ls".into(),
            enter: false,
            scope: Default::default(),
        });
        let _ = app.update(Message::settings_changed(changed));
        assert!(
            !folder.join("config.toml").exists(),
            "only the snippets changed: the config file is left alone"
        );
        assert_eq!(mode_of(&file), 0o600);
        assert!(std::fs::read_to_string(&file)
            .unwrap()
            .contains("name = \"New\""));
        assert!(
            folder.join("snippets.toml.bak").exists(),
            "the file had an entry Patina could not keep: backed up first"
        );
        assert_eq!(mode_of(&folder.join("snippets.toml.bak")), 0o600);
        // Our own write is not reloaded as an outside change.
        let _ = app.update(Message::NoticesDismiss);
        let before = app.settings.clone();
        app.reload_snippets();
        assert_eq!(app.settings, before);
        assert!(
            app.notices
                .iter()
                .all(|notice| !notice.contains("snippets")),
            "{:?}",
            app.notices
        );

        // A hand edit is picked up by the poll (the stamp differs), with the settings page showing it.
        let _ = app.update(Message::Title(titlebar::Event::OpenSettings));
        let _ = app.settings_message(settings_ui::Message::Select(
            settings_ui::Category::Snippets,
        ));
        std::fs::write(&file, "[[snippet]]\nname = \"By hand\"\ntext = \"echo hand-{{x}}\"\n\n[[snippet]]\nname = \"by HAND\"\ntext = \"dup\"\n").unwrap();
        app.snippets_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        let names: Vec<&str> = app
            .settings
            .snippets
            .list
            .iter()
            .map(|snippet| snippet.name.as_str())
            .collect();
        assert_eq!(names, ["By hand"]);
        assert_eq!(app.notices.len(), 1, "the duplicate name is reported");
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().snippets.name,
            "By hand"
        );
        // A file that cannot be understood keeps what is there and says so.
        std::fs::write(&file, "not a toml file\nat all\n").unwrap();
        app.snippets_file.stamp = None;
        let _ = app.update(Message::ConfigPoll);
        assert_eq!(app.settings.snippets.list.len(), 1);
        assert!(app.notices.len() >= 2);
        // Deleted: the snippets stay until the next save.
        std::fs::remove_file(&file).unwrap();
        app.snippets_file.stamp = None;
        app.reload_snippets();
        assert_eq!(app.settings.snippets.list.len(), 1);

        // A reload of config.toml leaves the snippets alone.
        std::fs::write(
            folder.join("settings.toml"),
            "[appearance]\nfont_size = 16.0\n",
        )
        .unwrap();
        app.config_file.stamp = None;
        app.reload_settings();
        assert_eq!(app.settings.appearance.font_size, 16.0);
        assert_eq!(
            app.settings.snippets.list.len(),
            1,
            "the snippets are not in config.toml"
        );
        // And config.toml never holds a snippet.
        let _ = app.update(Message::settings_changed({
            let mut settings = app.settings.clone();
            settings.appearance.font_size = 17.0;
            settings
        }));
        assert!(!std::fs::read_to_string(folder.join("config.toml"))
            .unwrap()
            .contains("snippet"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_snippets_file_at_start_never_crashes() {
        for (name, bytes) in [
            ("garbage", b"\x00\x01[[[\n=\n".to_vec()),
            ("binary", vec![0xff, 0xfe, 0x00, 0x41]),
            ("empty", Vec::new()),
            ("huge", vec![b'#'; (config::MAX_FILE_BYTES + 5) as usize]),
        ] {
            let dir = temp_dir(&format!("snippets-broken-{name}"));
            std::fs::create_dir_all(dir.join("patina")).unwrap();
            std::fs::write(dir.join("patina").join("snippets.toml"), bytes).unwrap();
            let app = app_with_config(&dir);
            assert!(app.settings.snippets.list.is_empty(), "{name}");
            let _ = std::fs::remove_dir_all(&dir);
        }
        // A directory in place of the file.
        let dir = temp_dir("snippets-dir");
        std::fs::create_dir_all(dir.join("patina").join("snippets.toml")).unwrap();
        assert!(app_with_config(&dir).settings.snippets.list.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_snippet_shortcut_is_free_and_rebindable() {
        let keymap = Keymap::default();
        assert_eq!(keymap.shortcut_label(Action::OpenSnippets), "Ctrl+Shift+S");
        let owners: Vec<Action> = Action::ALL
            .into_iter()
            .filter(|action| keymap.shortcut_label(*action) == "Ctrl+Shift+S")
            .collect();
        assert_eq!(
            owners,
            [Action::OpenSnippets],
            "no other action has the chord"
        );
        assert_eq!(Action::from_id("snippets.open"), Some(Action::OpenSnippets));
    }

    fn layout_of(name: &str, cwd: &str, tabs: &[&str]) -> layouts::SavedLayout {
        layouts::SavedLayout {
            windows: Vec::new(),
            shown: Vec::new(),
            id: layouts::LayoutId::fresh(),
            name: name.to_owned(),
            active: tabs.len() - 1,
            tabs: tabs
                .iter()
                .map(|tab| layouts::SavedTab {
                    options: session_state::TabOptions {
                        name: Some((*tab).to_owned()),
                        ..session_state::TabOptions::default()
                    },
                    page: crate::session_state::testing::page(
                        session_state::testing::Layout::Pane {
                            cwd: Some(cwd.to_owned()),
                            name: None,
                            launch: None,
                            excluded: false,
                            profile: None,
                            agent: None,
                            plugin_view: None,
                        },
                        0,
                    ),
                })
                .collect(),
        }
    }

    fn tab_titles(app: &App) -> Vec<Option<&str>> {
        app.w.tabs.iter().map(|tab| tab.name.as_deref()).collect()
    }

    #[test]
    fn layouts_open_from_the_palette_and_the_menu_and_host_panes_wait() {
        let dir = temp_dir("layouts-open");
        let cwd = dir.to_str().unwrap().to_owned();
        let mut app = app_with_config(&dir);
        let mut ops = layout_of("Ops", &cwd, &["api"]);
        let first = session_state::testing::Layout::of(&ops.tabs[0].page.root);
        let tree = session_state::testing::Layout::Split {
            axis: session_state::testing::SplitAxis::Vertical,
            ratio: 0.3,
            a: Box::new(first),
            b: Box::new(session_state::testing::Layout::Pane {
                cwd: None,
                name: Some("web".into()),
                launch: session_state::LaunchSnap::new("web01", Some("admin"), hosts::Connect::Ssh),
                excluded: true,
                profile: None,
                agent: None,
                plugin_view: None,
            }),
        };
        ops.tabs[0].page = session_state::testing::page(tree, 1);
        let mut changed = app.settings.clone();
        changed.layouts.list.push(ops.clone());
        let _ = app.update(Message::settings_changed(changed));
        // Saved to layouts.toml (0600), not to config.toml.
        let file = dir.join("patina").join("layouts.toml");
        assert_eq!(mode_of(&file), 0o600);
        assert!(!dir.join("patina").join("config.toml").exists());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("web01") && text.contains("page = \""),
            "{text}"
        );

        // The palette lists it; running it adds the tab after the ones there are and shows it.
        let entries = palette_entries::build(&app.palette_snapshot());
        assert!(entries
            .iter()
            .any(|entry| entry.command == palette_entries::Command::OpenLayout("Ops".into())));
        let _ = app.run_palette_command(palette_entries::Command::OpenLayout("Ops".into()));
        assert_eq!(app.w.tabs.len(), 2);
        assert_eq!(app.w.active, 1);
        assert_eq!(app.w.tabs[1].name.as_deref(), Some("api"));
        assert_eq!(app.tab().panes.len(), 2);
        // The host pane waits for "Connect": nothing connects by itself.
        let web = pane_named(&app, "web");
        assert_eq!(web.status, connection::Status::Disconnected);
        assert!(!web.session.has_process());
        assert!(web.broadcast_excluded);
        assert_eq!(
            web.launch,
            Some(connection::Launch {
                host: "web01".into(),
                user: Some("admin".into()),
                connect: hosts::Connect::Ssh
            })
        );
        assert_eq!(app.focused().id, web.id, "the saved focus");

        // The menu at "+" lists it after the profiles and opens it too.
        let _ = app.update(Message::Title(titlebar::Event::NewTabMenu));
        let menu = app.w.profile_menu.as_ref().unwrap();
        assert_eq!(menu.items.len(), 2);
        assert!(menu.items[1].layout);
        named_key(&mut app, Named::End, Modifiers::empty());
        named_key(&mut app, Named::Enter, Modifiers::empty());
        assert!(app.w.profile_menu.is_none());
        assert_eq!(app.w.tabs.len(), 3);
        assert_eq!(app.w.active, 2);

        // A layout that is gone says so and opens nothing.
        let _ = app.run_palette_command(palette_entries::Command::OpenLayout("Gone".into()));
        assert_eq!(app.w.tabs.len(), 3);
        assert!(app.notices.iter().any(|notice| notice.contains("Gone")));

        // The next start reads the same layouts.
        let restarted = app_with_config(&dir);
        assert_eq!(restarted.settings.layouts.list, [ops]);
        assert!(restarted.notices.is_empty(), "{:?}", restarted.notices);
    }

    #[test]
    fn a_layout_keeps_its_tab_options_and_its_pinned_tabs_join_the_pinned_ones() {
        let dir = temp_dir("layouts-pins");
        let cwd = dir.to_str().unwrap().to_owned();
        let mut app = app();
        app.new_tab();
        app.set_pinned(1, true);
        let mut layout = layout_of("Pins", &cwd, &["a", "b"]);
        layout.tabs[0].options.pinned = true;
        layout.tabs[0].options.protected = true;
        layout.tabs[1].options.color = Some(session_state::TabColor::Copper);
        app.settings.layouts.list.push(layout);
        let _ = app.open_layout("Pins");
        let shown: Vec<(Option<&str>, bool)> = app
            .w
            .tabs
            .iter()
            .map(|tab| (tab.name.as_deref(), tab.pinned))
            .collect();
        assert_eq!(
            shown,
            [
                (None, true),
                (Some("a"), true),
                (None, false),
                (Some("b"), false)
            ]
        );
        assert!(app.w.tabs[1].protected && !app.w.tabs[3].protected);
        assert_eq!(app.w.tabs[3].color, Some(session_state::TabColor::Copper));
        assert_eq!(app.w.active, 3, "the layout's active tab is shown");
        // The session keeps them as they are.
        let saved = session_state::sanitize(app.snapshot()).unwrap();
        let pins: Vec<bool> = saved.tabs.iter().map(|tab| tab.options.pinned).collect();
        assert_eq!(pins, [true, true, false, false]);
        assert!(saved.tabs[1].options.protected);
        // Saving the window as a layout keeps the options too.
        let _ = app.run_palette_command(palette_entries::Command::SaveWindowAsLayout);
        let window = app.settings.layouts.get("Window").unwrap();
        let options: Vec<&session_state::TabOptions> =
            window.tabs.iter().map(|tab| &tab.options).collect();
        assert_eq!(options[1], &app.w.tabs[1].options());
        assert_eq!(options[3].color, Some(session_state::TabColor::Copper));
    }

    #[test]
    fn the_tab_or_the_window_is_saved_as_a_layout_and_shown_to_be_named() {
        let dir = temp_dir("layouts-save");
        let mut app = app_with_config(&dir);
        let _ = app.run_action(Action::SplitBeside);
        app.new_tab();
        assert_eq!(app.w.tabs.len(), 2);
        let _ = app.run_palette_command(palette_entries::Command::SaveWindowAsLayout);
        let list = &app.settings.layouts.list;
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Window");
        assert_eq!(
            (list[0].tabs.len(), list[0].pane_count(), list[0].active),
            (2, 3, 1)
        );
        // The settings show the new layout, ready to be named.
        let dialog = app.settings_dialog.as_ref().expect("the settings are open");
        assert_eq!(dialog.category, settings_ui::Category::Layouts);
        assert_eq!(dialog.layouts.selected, Some(0));
        assert_eq!(dialog.layouts.name, "Window");
        let _ = app.close_settings();

        app.select_tab(0);
        let _ = app.run_palette_command(palette_entries::Command::SaveTabAsLayout);
        let list = &app.settings.layouts.list;
        assert_eq!(list.len(), 2);
        assert_eq!((list[1].tabs.len(), list[1].pane_count()), (1, 2));
        assert_eq!(
            app.settings_dialog.as_ref().unwrap().layouts.selected,
            Some(1)
        );
        // Renaming on the page follows the rules and is saved.
        let _ = app.settings_message(settings_ui::Message::Layouts(settings_layouts::Msg::Name(
            "window".into(),
        )));
        let _ = app.close_settings();
        assert_ne!(
            app.settings.layouts.list[1].name, "window",
            "taken (case-insensitive)"
        );
        let _ = app.run_palette_command(palette_entries::Command::SaveTabAsLayout);
        let _ = app.settings_message(settings_ui::Message::Layouts(settings_layouts::Msg::Name(
            "Two panes".into(),
        )));
        let _ = app.close_settings();
        assert_eq!(app.settings.layouts.list[2].name, "Two panes");
        let restarted = app_with_config(&dir);
        assert_eq!(restarted.settings.layouts.list, app.settings.layouts.list);
    }

    #[test]
    fn the_start_opens_the_session_the_start_layout_or_both() {
        use config::OnStart;
        let dir = temp_dir("layouts-start");
        let cwd = dir.to_str().unwrap().to_owned();
        let file = dir.join("session.json");
        let rest = session_state::Snapshot::new(
            0,
            vec![session_state::TabSnap {
                title: None,
                page: crate::session_state::testing::page(
                    session_state::testing::Layout::Pane {
                        cwd: Some(cwd.clone()),
                        name: None,
                        launch: None,
                        excluded: false,
                        profile: None,
                        agent: None,
                        plugin_view: None,
                    },
                    0,
                ),
                group: None,
                options: session_state::TabOptions {
                    name: Some("Rest".into()),
                    ..session_state::TabOptions::default()
                },
            }],
        );
        let reset = || session_state::save(&file, &rest).unwrap();
        let settings = |on_start: OnStart, start: &str| {
            let mut settings = config::Settings::default();
            settings.general.on_start = on_start;
            settings.layouts.list = vec![layout_of("Morning", &cwd, &["mail", "logs"])];
            settings.layouts.start = start.to_owned();
            settings
        };

        reset();
        let (app, _) = App::with_settings(
            sh(),
            Some(file.clone()),
            settings(OnStart::Session, "Morning"),
        );
        assert_eq!(tab_titles(&app), [Some("Rest")]);

        reset();
        let (mut app, _) = App::with_settings(
            sh(),
            Some(file.clone()),
            settings(OnStart::Layout, "Morning"),
        );
        assert_eq!(tab_titles(&app), [Some("mail"), Some("logs")]);
        assert_eq!(app.w.active, 1, "the layout's active tab");
        // The session is still remembered, without the start layout's tabs: they come from the
        // layout, and a restore after a crash must not open them a second time.
        app.new_tab();
        app.save_session();
        assert_eq!(session_state::load(&file).unwrap().tabs.len(), 1);
        app.recovery.offer = recovery::offer(true, &file, true, false, session_state::load);
        let _ = app.update(Message::Recovery(recovery_app::Msg::Restore));
        assert_eq!(
            app.w.tabs.len(),
            4,
            "mail, logs, the new tab and its restored copy"
        );

        reset();
        let (mut app, _) =
            App::with_settings(sh(), Some(file.clone()), settings(OnStart::Both, "Morning"));
        assert_eq!(tab_titles(&app), [Some("mail"), Some("logs"), Some("Rest")]);
        assert_eq!(app.w.active, 2, "the session's active tab wins");
        assert!(app.notices.is_empty(), "{:?}", app.notices);
        // The session keeps only the rest: the start layout brings its tabs back.
        app.new_tab();
        app.save_session();
        let saved = session_state::load(&file).unwrap();
        assert_eq!(saved.tabs.len(), 2);
        assert_eq!(saved.tabs[0].options.name.as_deref(), Some("Rest"));
        let (mut app, _) =
            App::with_settings(sh(), Some(file.clone()), settings(OnStart::Both, "Morning"));
        assert_eq!(
            app.w.tabs.len(),
            4,
            "the layout's two tabs, then the rest of the session"
        );
        // Only the start layout's tabs left: an empty rest, nothing old comes back.
        let start = app.settings.layouts.start_layout().unwrap().id;
        for tab in &mut app.w.tabs {
            tab.layouts.push(start);
        }
        app.save_session();
        assert!(session_state::load(&file).is_none());

        // A start layout that is gone: a hint, and the session as without one.
        reset();
        let (app, _) =
            App::with_settings(sh(), Some(file.clone()), settings(OnStart::Layout, "Gone"));
        assert_eq!(tab_titles(&app), [Some("Rest")]);
        assert_eq!(app.notices.len(), 1);
        assert!(app.notices[0].contains("Gone"), "{:?}", app.notices);
        let (app, _) = App::with_settings(sh(), Some(file.clone()), settings(OnStart::Both, ""));
        assert_eq!(tab_titles(&app), [Some("Rest")]);
        assert_eq!(app.notices.len(), 1);

        // Both without "Restore session": the start layout alone.
        let mut off = settings(OnStart::Both, "Morning");
        off.general.restore_session = false;
        let (app, _) = App::with_settings(sh(), Some(file.clone()), off);
        assert_eq!(tab_titles(&app), [Some("mail"), Some("logs")]);

        // A second window (another one owns the session) starts with one fresh tab.
        let (app, _) = App::with_settings(sh(), None, settings(OnStart::Layout, "Morning"));
        assert_eq!(tab_titles(&app), [None]);
        assert!(app.notices.is_empty());
    }

    /// The start layout "Morning" (two tabs) and a session with one other tab ("Rest").
    fn start_fixture(dir: &Path) -> (PathBuf, impl Fn(config::OnStart, &str) -> config::Settings) {
        let cwd = dir.to_str().unwrap().to_owned();
        let file = dir.join("session.json");
        let rest = session_state::Snapshot::new(
            0,
            vec![session_state::TabSnap {
                title: None,
                page: crate::session_state::testing::page(
                    session_state::testing::Layout::Pane {
                        cwd: Some(cwd.clone()),
                        name: None,
                        launch: None,
                        excluded: false,
                        profile: None,
                        agent: None,
                        plugin_view: None,
                    },
                    0,
                ),
                group: None,
                options: session_state::TabOptions {
                    name: Some("Rest".into()),
                    ..session_state::TabOptions::default()
                },
            }],
        );
        session_state::save(&file, &rest).unwrap();
        let settings = move |on_start: config::OnStart, start: &str| {
            let mut settings = config::Settings::default();
            settings.general.on_start = on_start;
            settings.layouts.list = vec![
                layout_of("Morning", &cwd, &["mail", "logs"]),
                layout_of("Other", &cwd, &["other"]),
            ];
            settings.layouts.start = start.to_owned();
            settings
        };
        (file, settings)
    }

    fn saved_names(file: &Path) -> Vec<String> {
        session_state::load(file)
            .map(|saved| saved.tabs)
            .unwrap_or_default()
            .into_iter()
            .map(|tab| tab.options.name.unwrap_or_default())
            .collect()
    }

    #[test]
    fn the_start_tabs_go_into_the_session_once_they_are_no_longer_the_start_layout() {
        use config::OnStart;
        let changes: [&dyn Fn(&mut config::Settings); 3] = [
            &|settings| {
                settings.layouts.remove(0);
            },
            &|settings| settings.layouts.start.clear(),
            &|settings| settings.layouts.start = "Other".into(),
        ];
        for (case, change) in changes.iter().enumerate() {
            let dir = temp_dir(&format!("start-gone-{case}"));
            let (file, settings) = start_fixture(&dir);
            let (mut app, _) =
                App::with_settings(sh(), Some(file.clone()), settings(OnStart::Both, "Morning"));
            assert_eq!(tab_titles(&app), [Some("mail"), Some("logs"), Some("Rest")]);
            app.save_session();
            assert_eq!(
                saved_names(&file),
                ["Rest"],
                "case {case}: left out while it is the start layout"
            );
            let mut changed = app.settings.clone();
            change(&mut changed);
            let _ = app.update(Message::settings_changed(changed));
            app.save_session();
            assert_eq!(
                saved_names(&file),
                ["mail", "logs", "Rest"],
                "case {case}: nothing is lost"
            );
        }
    }

    #[test]
    fn the_start_layout_never_comes_back_twice() {
        use config::OnStart;
        // Opened by hand, then "Both" is switched on.
        let dir = temp_dir("start-twice-open");
        let (file, settings) = start_fixture(&dir);
        let (mut app, _) = App::with_settings(
            sh(),
            Some(file.clone()),
            settings(OnStart::Session, "Morning"),
        );
        assert_eq!(tab_titles(&app), [Some("Rest")]);
        let _ = app.open_layout("Morning");
        let mut both = app.settings.clone();
        both.general.on_start = OnStart::Both;
        let _ = app.update(Message::settings_changed(both));
        app.save_session();
        assert_eq!(saved_names(&file), ["Rest"]);
        let (again, _) = App::with_settings(sh(), Some(file.clone()), app.settings.clone());
        assert_eq!(
            tab_titles(&again),
            [Some("mail"), Some("logs"), Some("Rest")]
        );

        // The window saved as a layout, renamed and made the start layout under "Both".
        let dir = temp_dir("start-twice-save");
        let (file, settings) = start_fixture(&dir);
        let (mut app, _) =
            App::with_settings(sh(), Some(file.clone()), settings(OnStart::Session, ""));
        app.new_tab();
        app.w.tabs[1].name = Some("Second".into());
        let _ = app.run_palette_command(palette_entries::Command::SaveWindowAsLayout);
        let _ = app.close_settings();
        let index = app.settings.layouts.list.len() - 1;
        let mut changed = app.settings.clone();
        changed.layouts.rename(index, "Desk").unwrap();
        changed.layouts.start = "Desk".into();
        changed.general.on_start = OnStart::Both;
        let _ = app.update(Message::settings_changed(changed));
        app.save_session();
        assert!(saved_names(&file).is_empty(), "the layout brings them all");
        let (again, _) = App::with_settings(sh(), Some(file.clone()), app.settings.clone());
        assert_eq!(tab_titles(&again), [Some("Rest"), Some("Second")]);
        // A copy of a start tab is a tab of its own: it is kept in the session.
        let mut app = again;
        let first = app.w.tabs[0].id;
        tab_choice(&mut app, first, tabmenu::Choice::Duplicate);
        app.save_session();
        assert_eq!(saved_names(&file), ["Rest"]);
    }

    /// Changes `path` on disk behind the app's back (a hand edit the poll has not seen).
    fn hand_edit(path: &Path) {
        let mut text = std::fs::read_to_string(path).unwrap();
        text.push_str("\n# edited by hand\n");
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn the_start_layout_and_the_list_stay_in_step_when_a_save_is_skipped() {
        for edited in ["config.toml", "layouts.toml"] {
            let dir = temp_dir(&format!("start-step-{edited}"));
            let cwd = dir.to_str().unwrap().to_owned();
            let mut app = app_with_config(&dir);
            let mut settings = app.settings.clone();
            settings.layouts.list = vec![layout_of("Work", &cwd, &["a"])];
            settings.layouts.start = "Work".into();
            let _ = app.update(Message::settings_changed(settings));
            assert!(app_with_config(&dir)
                .settings
                .layouts
                .start_layout()
                .is_some());
            hand_edit(&dir.join("patina").join(edited));
            let mut renamed = app.settings.clone();
            renamed.layouts.rename(0, "Office").unwrap();
            assert_eq!(renamed.layouts.start, "Office");
            let _ = app.update(Message::settings_changed(renamed));
            let start = app.settings.layouts.start_layout().map(|l| l.name.clone());
            assert_eq!(
                start.as_deref(),
                Some("Work"),
                "{edited}: the change is to be repeated"
            );
            let restarted = app_with_config(&dir);
            assert_eq!(
                restarted
                    .settings
                    .layouts
                    .start_layout()
                    .map(|l| l.name.as_str()),
                Some("Work"),
                "{edited}: the files agree"
            );
            assert!(app.notices.iter().any(|n| n.contains("Please repeat")));
        }
    }

    fn only_pane(app: &App, index: usize) -> PaneId {
        app.w.tabs[index]
            .panes
            .iter()
            .next()
            .map(|(_, pane)| pane.id)
            .unwrap()
    }

    fn shell_ends(app: &mut App, pane: PaneId) {
        let _ = app.update(Message::Term(pane, TermEvent::Exit(Some(0))));
        let _ = app.update(Message::Term(pane, TermEvent::Exit(None)));
    }

    #[test]
    fn a_second_question_keeps_the_tabs_whose_shell_ended() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_choice(&mut app, ids[1], tabmenu::Choice::ToggleProtect);
        tab_choice(&mut app, ids[2], tabmenu::Choice::ToggleProtect);
        // Both shells end: one question for both, keeping restarts both.
        let (a, b) = (only_pane(&app, 1), only_pane(&app, 2));
        shell_ends(&mut app, a);
        shell_ends(&mut app, b);
        assert_eq!(
            app.w.pending_close.as_ref().map(|p| p.why.clone()),
            Some(tabmenu::CloseWhy::EndedMany(2))
        );
        let _ = app.view();
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert!(app.w.pending_close.is_none());
        assert_ne!(only_pane(&app, 1), a);
        assert_ne!(only_pane(&app, 2), b);
        // A shell ends, then the window is closed from outside: Cancel still restarts it.
        let a = only_pane(&app, 1);
        shell_ends(&mut app, a);
        let _ = app.update(Message::CloseRequested);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|p| &p.why),
            Some(tabmenu::CloseWhy::Window { .. })
        ));
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_ne!(only_pane(&app, 1), a, "a new shell runs");
        assert_eq!(tab_ids(&app), ids);
        // Asked to close the tab, then its shell ends: that is asked, not swallowed.
        app.select_tab(2);
        named_key(&mut app, Named::F4, Modifiers::CTRL);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|p| &p.why),
            Some(tabmenu::CloseWhy::Tab(_))
        ));
        let b = only_pane(&app, 2);
        shell_ends(&mut app, b);
        assert!(matches!(
            app.w.pending_close.as_ref().map(|p| &p.why),
            Some(tabmenu::CloseWhy::Ended(_))
        ));
        // Closing from a later question closes the tab and restarts nobody else.
        let a = only_pane(&app, 1);
        shell_ends(&mut app, a);
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Confirm));
        assert_eq!(tab_ids(&app), vec![ids[0]]);
    }

    #[test]
    fn the_close_question_comes_over_the_dialogs_and_shortens_titles() {
        let mut app = app();
        let first = app.w.tabs[0].id;
        tab_choice(&mut app, first, tabmenu::Choice::ToggleProtect);
        let _ = app.open_palette(None);
        assert!(app.w.palette.is_some());
        let _ = app.update(Message::CloseRequested);
        assert!(app.w.palette.is_none() && app.w.pending_close.is_some());
        let _ = app.view();
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.pending_close.is_none());
        // The settings close too (what was typed in them is applied).
        app.open_settings();
        let _ = app.update(Message::CloseRequested);
        assert!(app.settings_dialog.is_none() && app.w.pending_close.is_some());
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        // An open name field closes with it and keeps its text.
        let id = app.w.tabs[0].id;
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        tab_event(&mut app, titlebar::Event::RenameInput("kept".into()));
        let _ = app.update(Message::CloseRequested);
        assert!(app.w.tab_rename.is_none());
        assert_eq!(app.w.tabs[0].name.as_deref(), Some("kept"));
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        // A long title set by a program is shortened in the question.
        app.w.tabs[0].name = Some(format!("x” is not protected. “{}", "y".repeat(100)));
        tab_event(&mut app, titlebar::Event::CloseTab(id));
        let Some(tabmenu::CloseWhy::Tab(label)) =
            app.w.pending_close.as_ref().map(|p| p.why.clone())
        else {
            panic!("asked");
        };
        assert!(
            label.chars().count() <= QUESTION_LABEL_CHARS && label.contains('…'),
            "{label}"
        );
    }

    #[test]
    fn keeping_a_tab_ends_the_recording_of_its_old_shell() {
        let dir = recording_dir("keep-tab");
        let mut app = recording_app(&dir);
        let first = app.w.tabs[0].id;
        tab_choice(&mut app, first, tabmenu::Choice::ToggleProtect);
        let old = app.focused().id;
        let _ = app.update(Message::Menu(menu::Message::ToggleRecording(old)));
        assert!(app.focused().session.is_recording());
        let started = app
            .focused()
            .recording
            .as_ref()
            .map(|info| info.started_notice.clone())
            .unwrap();
        assert!(app.notices.contains(&started));
        shell_ends(&mut app, old);
        let _ = app.update(Message::CloseConfirm(tabmenu::CloseMsg::Cancel));
        assert_ne!(app.focused().id, old);
        assert!(app
            .notices
            .iter()
            .any(|notice| notice.starts_with("Evidence log saved: ")));
        assert!(!app.notices.contains(&started), "{:?}", app.notices);
    }

    #[test]
    fn keys_the_tab_name_field_does_not_take_never_reach_the_shell() {
        let mut app = app();
        chord(&mut app, "T");
        let id = app.tab().id;
        tab_event(&mut app, titlebar::Event::RenameTab(id));
        let _ = app.update(press(
            Key::Character("d".into()),
            Modifiers::CTRL,
            Some("\u{4}"),
        ));
        let _ = app.update(press(
            Key::Character("u".into()),
            Modifiers::CTRL,
            Some("\u{15}"),
        ));
        named_key(&mut app, Named::Tab, Modifiers::empty());
        named_key(&mut app, Named::ArrowUp, Modifiers::empty());
        type_text(&mut app, "x");
        assert_eq!(app.focused().line.line(), "");
        assert!(!app.focused().line.uncertain());
        assert!(app.w.tab_rename.is_some());
        assert_eq!(app.tab().id, id);
    }

    #[test]
    fn a_tab_drag_ends_with_the_tabs_own_release_and_when_the_pins_change() {
        let mut app = app();
        chord(&mut app, "T");
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        // The press and the release came in one batch: the tab saw both.
        tab_event(&mut app, titlebar::Event::SelectTab(ids[0]));
        tab_event(&mut app, titlebar::Event::TabRelease);
        assert!(app.w.tab_drag.is_none());
        for x in [10.0, 300.0] {
            let _ = app.update(Message::TabDragMove(iced::Point::new(x, 10.0)));
        }
        assert!(app.w.tab_drag.is_none());
        assert_eq!(tab_ids(&app), ids);
        // Escape lets go of a tab that is only pressed (its release may be lost).
        tab_event(&mut app, titlebar::Event::SelectTab(ids[1]));
        named_key(&mut app, Named::Escape, Modifiers::empty());
        assert!(app.w.tab_drag.is_none());
        // The tab menu ends a press too.
        tab_event(&mut app, titlebar::Event::SelectTab(ids[1]));
        tab_event(&mut app, titlebar::Event::TabMenu(ids[0]));
        assert!(app.w.tab_drag.is_none());
        let _ = app.update(Message::TabMenu(tabmenu::Message::Dismiss));
        // Another tab pinned meanwhile: the area changed, the drag ends.
        tab_event(&mut app, titlebar::Event::SelectTab(ids[2]));
        app.set_pinned(0, true);
        let _ = app.update(Message::AnimTick);
        assert!(app.w.tab_drag.is_none());
    }

    #[test]
    fn a_closed_tab_takes_its_name_field_and_its_menu_along() {
        let mut app = app();
        chord(&mut app, "T");
        let ids = tab_ids(&app);
        tab_event(&mut app, titlebar::Event::RenameTab(ids[1]));
        let _ = app.run_action(Action::CloseTab);
        assert_eq!(tab_ids(&app), vec![ids[0]]);
        assert!(app.w.tab_rename.is_none());
        chord(&mut app, "T");
        let second = app.tab().id;
        tab_event(&mut app, titlebar::Event::TabMenu(second));
        let _ = app.close_tabs_now(&[second]);
        assert!(app.w.tab_menu.is_none());
    }

    #[test]
    fn only_one_input_field_is_open_with_the_tab_name_field() {
        let mut app = app();
        let _ = app.run_action(Action::Search);
        assert!(app.focused().search.is_some());
        let _ = app.run_action(Action::RenameTab);
        assert!(app.focused().search.is_none(), "the search bar closed");
        assert!(app.w.tab_rename.is_some());
        let _ = app.run_action(Action::Search);
        assert!(app.w.tab_rename.is_none(), "the name field closed");
        let _ = app.run_action(Action::RenameTab);
        let _ = app.run_action(Action::RenamePane);
        assert!(app.w.tab_rename.is_none());
        assert!(app.focused().rename.is_some());
        let _ = app.run_action(Action::RenameTab);
        assert!(app.focused().rename.is_none());
    }

    #[test]
    fn a_copy_of_a_group_tab_is_a_plain_tab() {
        let mut app = app();
        app.w.tabs[0].group = Some(group::GroupTag {
            id: 7,
            name: "web".into(),
        });
        app.w.tabs[0].title = Some("web (1/2)".into());
        let first = app.w.tabs[0].id;
        tab_choice(&mut app, first, tabmenu::Choice::Duplicate);
        assert_eq!(app.w.tabs.len(), 2);
        assert!(app.w.tabs[1].group.is_none());
        assert!(app.w.tabs[1].title.is_none());
    }

    #[test]
    fn terminal_events_reach_the_app_except_the_clipboard() {
        use std::os::unix::process::ExitStatusExt;

        use alacritty_terminal::term::ClipboardType;

        let event = |event| super::term_event(event);
        assert!(matches!(event(Event::Wakeup), Some(TermEvent::Wakeup)));
        assert!(matches!(event(Event::Title("t".into())), Some(TermEvent::Title(t)) if t == "t"));
        assert!(matches!(
            event(Event::ResetTitle),
            Some(TermEvent::ResetTitle)
        ));
        assert!(
            matches!(event(Event::PtyWrite("x".into())), Some(TermEvent::PtyWrite(x)) if x == "x")
        );
        assert!(matches!(event(Event::Bell), Some(TermEvent::Bell)));
        assert!(matches!(
            event(Event::ChildExit(std::process::ExitStatus::from_raw(3 << 8))),
            Some(TermEvent::Exit(Some(3)))
        ));
        // Killed by a signal: no exit code.
        assert!(matches!(
            event(Event::ChildExit(std::process::ExitStatus::from_raw(9))),
            Some(TermEvent::Exit(None))
        ));
        assert!(matches!(event(Event::Exit), Some(TermEvent::Exit(None))));
        let colour = event(Event::ColorRequest(1, Arc::new(|_| "c".to_owned())));
        assert!(matches!(colour, Some(TermEvent::ColorRequest(1, _))));
        let size = event(Event::TextAreaSizeRequest(Arc::new(|_| "s".to_owned())));
        assert!(matches!(size, Some(TermEvent::TextAreaSizeRequest(_))));
        // OSC 52 never gets anywhere: the clipboard stays untouched.
        assert!(event(Event::ClipboardStore(
            ClipboardType::Clipboard,
            "secret".into()
        ))
        .is_none());
        assert!(event(Event::ClipboardLoad(
            ClipboardType::Clipboard,
            Arc::new(|_| String::new())
        ))
        .is_none());
        assert!(event(Event::MouseCursorDirty).is_none());
        assert!(event(Event::CursorBlinkingChange).is_none());
    }
}
