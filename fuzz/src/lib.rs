// SPDX-License-Identifier: GPL-3.0-or-later
//! The entry points of the fuzz targets (`fuzz_targets/*.rs`), one function per parser.
//!
//! Patina is a binary crate, so its modules are compiled into this crate a second time,
//! straight from `../src`: `#[path]` on the inline module below names that folder, and the
//! files are read as they are (nothing is copied or changed). The re-export puts every
//! module at the root of this crate, so `crate::config` and the like inside them resolve
//! exactly as in the program.
//!
//! Left out: `main.rs` and `terminal_settings.rs`, the only module that needs items of
//! `main.rs` (`App`, `Message`). A new module in `../src/main.rs` that one of the modules
//! below refers to must be added here too (the fuzz job in CI fails to build otherwise).
//!
//! Most of the program is not used here, hence the lints that are off.

#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    unused_variables,
    unused_mut,
    unreachable_code
)]
#![allow(clippy::all)]

#[path = "../../src"]
mod patina {
    pub mod accent;
    pub mod anim;
    pub mod bars_store;
    pub mod base64;
    pub mod blocks;
    pub mod bookmarks;
    pub mod boxdraw;
    pub mod capture;
    pub mod changelog;
    pub mod cleantext;
    pub mod clock;
    pub mod colors;
    #[path = "../fuzz/src/commands_app_stub.rs"]
    pub mod commands_app;
    pub mod commands_facts;
    pub mod commands_table;
    pub mod compare;
    pub mod config;
    pub mod connection;
    pub mod conntype;
    pub mod copyfmt;
    pub mod cpu_time;
    pub mod crashlog;
    pub mod divider;
    pub mod editor;
    pub mod envpath;
    pub mod extras;
    pub mod first_start;
    pub mod focus;
    pub mod fonts;
    pub mod formats;
    pub mod git_info;
    pub mod graphics;
    pub mod group;
    pub mod guard;
    pub mod host_info;
    pub mod hostcopy;
    pub mod hostdialog;
    pub mod hostedit;
    pub mod hostlinks;
    pub mod hosts;
    pub mod hyperlinks;
    pub mod i18n;
    pub mod icons;
    pub mod instance;
    pub mod inventory_app;
    pub mod inventory_import;
    pub mod inventory_lists;
    pub mod inventory_store;
    pub mod kbd_guard;
    pub mod keymap;
    pub mod keys;
    pub mod kitty_keys;
    pub mod layouts;
    pub mod library;
    pub mod linkcard;
    pub mod links;
    pub mod listwindow;
    pub mod logging;
    pub mod loghl;
    pub mod menu;
    pub mod meter;
    pub mod mouse_report;
    pub mod notify;
    pub mod osc133;
    pub mod osc7;
    pub mod overlay;
    pub mod pages;
    pub mod palette;
    pub mod palette_entries;
    pub mod palette_match;
    pub mod panedrag;
    pub mod panelayout;
    pub mod panename;
    pub mod persist_client;
    pub mod persist_daemon;
    pub mod persist_proto;
    pub mod persist_ring;
    pub mod persist_sock;
    pub mod picker;
    pub mod plugin;
    #[path = "../fuzz/src/plugin_app_stub.rs"]
    pub mod plugin_app;
    pub mod plugin_marks;
    pub mod plugin_net;
    pub mod policy;
    pub mod portal;
    pub mod present;
    pub mod present_view;
    // The old paths of the modules that moved into `modules/`.
    pub use modules::relay as remote;
    pub use modules::tunnels::{
        list as tunnel_list, page as settings_tunnels, ssh as tunnels, vpn,
        vpn_page as settings_vpn,
    };
    pub mod modules {
        pub mod ai {
            pub mod classify;
            pub mod client;
            pub mod confluence;
            pub mod extract;
            pub mod gate;
            pub mod injection;
            pub mod levels;
            pub mod provider;
            pub mod rights;
            pub mod session_doc;
            pub mod settings;
            pub mod settings_levels;
            pub mod toolcall;
            // The texts of the module need the whole module list; the fuzz crate shows the id.
            pub fn t(id: &'static str) -> &'static str {
                id
            }
            pub fn ta(id: &str, _args: &[(&str, &str)]) -> String {
                id.to_owned()
            }
            pub fn tn(id: &str, _count: usize) -> String {
                id.to_owned()
            }
        }
        pub mod agents {
            #[path = "detect.rs"]
            pub mod detect;
            // The texts of the module need the whole module list; the fuzz crate shows the id.
            pub fn t(id: &'static str) -> &'static str {
                id
            }
            pub fn ta(id: &str, _args: &[(&str, &str)]) -> String {
                id.to_owned()
            }
        }
        pub mod case {
            pub mod card;
            pub mod de_case;
            pub mod de_evidence;
            pub mod evidence;
            pub mod evidence_list;
            pub mod file;
        }
        pub mod filler {
            pub mod de_password;
        }
        pub mod secrets {
            pub mod de_secret_access;
            pub mod de_secret_providers;
            pub mod de_secret_sources;
            pub mod de_secrets_ui;
            pub mod de_secrets_vault;
            // The KDBX reader and the providers that need no keyring (`secret_service` is left
            // out under `cfg(fuzzing)`: it needs the D-Bus keyring).
            pub mod providers;
            pub mod settings;
            // Of the password managers' wiring only what the Secrets page and the config use:
            // the remembered KeePass files, the names for scripts and the page's sections (the
            // rest needs `main.rs` and the keyring).
            pub mod sources {
                pub mod files;
                pub mod name;
                pub mod page;
                pub use files::{KdbxFile, MAX_FILES};
                pub use name::{SecretRef, SourceKind, MAX_REF};
            }
            // The vault (without the screen lock's D-Bus listener under `cfg(fuzzing)`) and a
            // stand-in for its application side (`app.rs` needs `main.rs`).
            #[path = "../../../fuzz/src/secrets_app_stub.rs"]
            pub mod app;
            pub mod vault;
            // The lock rules and the settings of the vault, the descriptors of the second
            // factors and the sealed blob of quick unlock (no clock, no D-Bus, no keyring).
            pub mod session {
                pub mod clock;
                pub mod factors;
                pub mod quick {
                    pub mod blob;
                    pub use blob::Reopened;
                }
                pub mod settings;
                pub use settings::{
                    LockRules, QuickCeiling, QuickMode, Rule, RuleId, RuleValue, SecretSettings,
                    SecretsPolicy, Strength,
                };
            }
            // The vault format 2: its parser and the opening of its entries (no files, no keyring).
            pub mod vault2;
        }
        pub mod checks {
            pub mod de_check_profiles;
            pub mod de_checks;
            pub mod engine;
            pub mod profiles;
            pub mod settings;
        }
        pub mod clipboard {
            #[path = "history.rs"]
            pub mod history;
        }
        #[path = "page.rs"]
        pub mod page;
        // The texts of the modules need the whole module list; the fuzz crate shows the id.
        pub fn mt(_module: &str, id: &'static str) -> &'static str {
            id
        }
        pub fn mtt(_module: &str, id: &'static str) -> &'static str {
            id
        }
        pub fn mta(_module: &str, id: &str, _args: &[(&str, &str)]) -> String {
            id.to_owned()
        }
        pub fn mtn(_module: &str, id: &str, _count: usize) -> String {
            id.to_owned()
        }
        pub mod broadcast {
            pub fn palette_title(
                _id: &str,
                _excluded: Option<bool>,
                _lang: crate::i18n::Lang,
            ) -> Option<&'static str> {
                None
            }
            pub mod filter;
            pub mod history;
            pub mod menu;
            pub mod ring;
            pub mod saved;
        }
        pub mod soc {
            pub mod decoder;
            pub mod ioc_marks;
            pub mod iocs;
        }
        pub mod presentation {
            pub const ID: &str = "presentation";
            pub mod settings;
        }
        pub mod store;
        pub mod relay {
            pub mod devices {
                pub mod access;
                pub mod book;
                pub mod brake;
                pub mod evidence;
                pub mod fido;
                pub mod keys;
                pub mod page;
                pub mod pairing;
                pub mod policy;
                pub mod qr;
            }
            // The relay list, the policy keys and the settings sections of the paths (the
            // connections need the relay client and the keyring, which the fuzz crate does not
            // build).
            pub mod paths {
                pub mod page;
                pub mod policy;
                pub mod relays;
                pub mod shell_proto;
            }
            // Relay management: stand-ins for the pages, the real ones need the relay client and
            // the keyring (see `team_stub.rs`).
            #[path = "../../../fuzz/src/team_stub.rs"]
            pub mod team;
            // Live sharing without the application side (`app.rs`, `lock.rs`, `status.rs`).
            pub mod share {
                pub mod command;
                pub mod hub;
                pub mod policy;
                pub mod proto;
                pub mod screen;
                pub mod settings;
            }
        }
        pub mod tunnels {
            pub mod list;
            pub mod page;
            pub mod ssh;
            pub mod vpn;
            pub mod vpn_page;
        }
        pub mod preview {
            pub mod csv;
            pub mod doc;
            pub mod json;
            pub mod markdown;
            pub mod saved;
            pub mod text;
            pub mod tree;
            pub mod yaml;
            pub use doc::*;
        }
    }
    pub mod profile_menu;
    pub mod profiles;
    pub mod progress;
    pub mod ratelimit;
    pub mod recorder;
    pub mod recovery;
    pub mod render_mode;
    pub mod rights_app;
    pub mod rights_store;
    pub mod rights_titles;
    pub mod rule_form;
    pub mod rules;
    pub mod runbook;
    pub mod schemes;
    pub mod search;
    pub mod search_index;
    pub mod selection_text;
    pub mod semsearch;
    pub mod serial;
    pub mod serial_port;
    pub mod session;
    pub mod session_state;
    pub mod settings_agent;
    pub mod settings_app;
    pub mod settings_conn;
    pub mod settings_editor;
    pub mod settings_extras;
    pub mod settings_hosts;
    pub mod settings_inventory;
    pub mod settings_keys;
    pub mod settings_layouts;
    pub mod settings_library;
    pub mod settings_meter;
    pub mod settings_pages;
    pub mod settings_plugins;
    pub mod settings_policy;
    pub mod settings_profiles;
    pub mod settings_rights;
    pub mod settings_rules;
    pub mod settings_save;
    pub mod settings_search;
    pub mod settings_selections;
    pub mod settings_snippets;
    pub mod settings_tools;
    pub mod settings_transfer;
    pub mod settings_ui;
    pub mod settings_workspaces;
    pub mod sftp;
    pub mod shell_modes;
    pub mod shellint;
    pub mod snippet_card;
    pub mod snippet_scope;
    pub mod snippets;
    pub mod startup;
    pub mod subprocess;
    pub mod tabdrag;
    pub mod table;
    pub mod tabmenu;
    pub mod tap;
    pub mod theme;
    pub mod theme_editor;
    pub mod themefile;
    pub mod ticker;
    pub mod timestamp;
    pub mod tip;
    pub mod titlebar;
    pub mod tmux_cm;
    pub mod tmux_layout;
    pub mod toast;
    pub mod tokens_iced;
    pub mod toolcheck;
    pub mod transfer;
    pub mod tzif;
    pub mod ui;
    pub mod update_check;
    pub mod updater;
    pub mod urlhost;
    pub mod userhost;
    pub mod ustar;
    pub mod view;
    pub mod whatsnew;
    pub mod whatsnew_data;
    pub mod workspaces;
}

pub(crate) use patina::*;

mod ai_docs;
mod ai_replies;
mod blocks_marks;
mod broadcasting;
mod case_files;
mod classify_command;
mod confluence_pages;
mod core_commands;
mod core_crates;
mod dock_crates;
mod editor_input;
mod evidence_files;
mod export;
mod files;
mod images;
mod input;
mod ioc_lists;
mod kdbx_files;
mod keyboard;
mod layout_json;
mod library_files;
mod link;
mod plugin7_files;
mod plugin_calls;
mod plugin_counter;
mod plugin_repos;
mod plugin_stores;
mod preview_files;
mod readings;
mod relay_paths;
mod rule_files;
mod runbooks;
mod search_indexes;
mod serial_files;
mod sessions;
mod settings_crates;
mod sftp_replies;
mod share;
mod shell_messages;
mod soc_tools;
mod stream;
mod table_view;
mod team;
mod times;
mod tmux;
mod tunnel_files;
mod vault2_files;
mod vault_factors;
mod vault_files;
mod wireguard;
mod workspace_file;

pub use ai_docs::ai_doc;
pub use ai_replies::ai_reply;
pub use blocks_marks::blocks;
pub use broadcasting::{broadcast_filter, compare_output};
pub use case_files::case_file;
pub use classify_command::classify_command;
pub use confluence_pages::confluence_storage;
pub use core_commands::{core_args, core_chord};
pub use core_crates::{fluent_text, when_expr};
pub use dock_crates::{bar_layout, mark_pattern};
pub use editor_input::editor_input;
pub use evidence_files::{evidence_log, redact};
pub use export::export_file;
pub use files::{
    bars_toml, config_toml, hosts_toml, inventory_json, layouts_toml, modules_toml, policy_toml,
    rights_toml, run_marker, session_json, snippets_toml, theme_file,
};
pub use images::{kitty_graphics, sixel};
pub use input::{chord, host_list, instance_request, link_guard, prompt, text_tools};
pub use ioc_lists::ioc_list;
pub use kdbx_files::kdbx;
pub use keyboard::kitty_keys;
pub use layout_json::layout_json;
pub use library_files::{host_info, library_conflict, library_manifest};
pub use link::{hybrid_crypto, link_handshake, link_pairing, link_protocol};
pub use plugin7_files::{plugin7_archive, plugin7_manifest, plugin7_target};
pub use preview_files::{preview_markdown, preview_structured};
/// Lua scripts of the plugin host (crates/patina-plugin-host/src/lua/fuzz.rs).
pub fn lua_script_load(data: &[u8]) {
    patina_plugin_host::lua::fuzz::script(data);
}
pub use plugin_calls::{plugin_card_args, plugin_patina_args};
pub use plugin_counter::plugin_counter;
pub use plugin_repos::plugin_repos;
pub use plugin_stores::plugin_store;
pub use readings::meter;
pub use relay_paths::{relay_invite, relays_toml};
pub use rule_files::{rule_placeholders, rules_toml};
pub use runbooks::runbook_parser;
pub use search_indexes::search_index;
pub use serial_files::serial_profile;
pub use sessions::session_protocol;
pub use settings_crates::{settings_file, ssh_config};
pub use sftp_replies::sftp_replies;
pub use share::share_messages;
pub use shell_messages::shell_messages;
pub use soc_tools::{decoder, ioc_search};
pub use stream::terminal;
pub use table_view::table_parser;
pub use team::{team_entry, team_wire};
pub use times::{timestamp, tzif};
pub use tmux::tmux_control;
pub use tunnel_files::tunnels_toml;
pub use vault2_files::vault2;
pub use vault_factors::vault_factors;
pub use vault_files::vault;
pub use wireguard::wireguard_conf;
pub use workspace_file::workspace_file;
