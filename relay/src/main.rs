//! The `patina-relay` program: run the relay, and manage its identity, invitations and access
//! keys. See `docs/relay.md`.

use patina_relay::config::{Config, Mode};
use patina_relay::identity::{Identity, IDENTITY_FILE};
use patina_relay::server::{self, Relay};
use patina_relay::store::Store;
use patina_relay::{backup, codes, log};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

const USAGE: &str = "\
usage: patina-relay [--config FILE] [COMMAND]

commands:
  serve                     run the relay (the default)
  init                      create the state folder and the identity key; on a terminal
                            also a one-time admin code
  admin-code                issue a new one-time admin code (replaces an unused one;
                            valid for [admin] code_valid_secs, default 24h)
  fingerprint               print the identity fingerprint clients pin
  invite [--name NAME] [--valid DURATION] [--uses N]
                            create an invitation code (default: 24h, one use)
  key new ID                create an access key for the config file
  invites                   list open invitations
  withdraw INVITATION-ID    withdraw an open invitation
  keys                      list access keys
  revoke ID                 revoke a redeemed access key (ends its connections)
  team status               the team: genesis fingerprint, members, folders, queue
  team log [--verify]       the team log, one entry per line; --verify checks every
                            signature and rule first (as Patina does)
  team pending              access keys that wait for approval (approved in Patina)
  backup FILE               write store, team log and shared objects to FILE (not the
                            identity key); works while the relay runs
  restore FILE [--force]    restore a backup (stop the relay first); --force replaces
                            existing invitations, access keys and team data

The config file defaults to /etc/patina-relay/relay.toml or $PATINA_RELAY_CONFIG.
Durations: 90s, 30m, 24h, 7d.";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("patina-relay: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(mut args: Vec<String>) -> Result<(), String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    if args.iter().any(|a| a == "--version") {
        println!("patina-relay {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut config_path = std::env::var_os("PATINA_RELAY_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/etc/patina-relay/relay.toml"));
    if let Some(i) = args.iter().position(|a| a == "--config") {
        if i + 1 >= args.len() {
            return Err("--config needs a file".into());
        }
        config_path = PathBuf::from(args.remove(i + 1));
        args.remove(i);
    }
    let config = Config::load(&config_path)?;
    let command = if args.is_empty() {
        "serve".to_string()
    } else {
        args.remove(0)
    };
    match (command.as_str(), args.as_slice()) {
        ("serve", []) => serve(config),
        ("init", []) => init(&config),
        ("admin-code", []) => {
            load_identity(&config.state_dir)?;
            let store = Store::open(&config.state_dir)?;
            let replaced = store.admin_code_open()?;
            let code = store.new_admin_code_valid(config.admin.code_valid_secs)?;
            print_admin_code(&code, config.admin.code_valid_secs);
            if replaced {
                println!("(the previous unused admin code no longer works)");
            }
            Ok(())
        }
        ("backup", [file]) => {
            let summary = backup::backup(&config.state_dir, Path::new(file))?;
            println!(
                "backup written to {file}: store.json, {} log entries, {} objects, {} bytes",
                summary.log_entries, summary.objects, summary.bytes
            );
            if !summary.skipped.is_empty() {
                println!(
                    "left out: {} damaged object file(s), see the warnings",
                    summary.skipped.len()
                );
            }
            for path in &summary.skipped {
                eprintln!(
                    "warning: {path} left out of the backup: damaged or larger than an object \
                     may be (the relay does not serve it either); remove the file"
                );
            }
            println!(
                "not in the backup: the identity key ({IDENTITY_FILE}). Keep a copy of it \
                 separately and safely: without it a restored relay has another fingerprint \
                 and its team log no longer verifies."
            );
            Ok(())
        }
        ("team", rest) => team_command(&config, rest),
        ("restore", [file]) => restore(&config, file, false),
        ("restore", [file, force]) if force == "--force" => restore(&config, file, true),
        ("fingerprint", []) => {
            println!("{}", load_identity(&config.state_dir)?.fingerprint());
            Ok(())
        }
        ("invite", rest) => invite(&config, rest),
        ("key", [new, id]) if new == "new" => new_key(id),
        ("keys", []) => list_keys(&config),
        ("invites", []) => {
            for invite in Store::open(&config.state_dir)?.read()?.invites {
                println!(
                    "{}\t{}\t{} use(s) left\tuntil {}",
                    invite.id(),
                    invite.name,
                    invite.uses_left,
                    log::utc(invite.expires)
                );
            }
            Ok(())
        }
        ("withdraw", [id]) => {
            if Store::open(&config.state_dir)?.withdraw(id)? {
                println!("withdrew invitation {id}");
                Ok(())
            } else {
                Err(format!("no open invitation {id}"))
            }
        }
        ("revoke", [id]) => {
            if Store::open(&config.state_dir)?.revoke(id)? {
                println!("revoked {id}; its connections end within seconds");
                Ok(())
            } else if config.access_keys.iter().any(|k| &k.id == id) {
                Err(format!(
                    "{id} is listed in the config file: remove it there and restart"
                ))
            } else {
                Err(format!("no access key {id}"))
            }
        }
        _ => Err(format!("unknown command\n{USAGE}")),
    }
}

fn load_identity(dir: &Path) -> Result<Identity, String> {
    let path = dir.join(IDENTITY_FILE);
    let bytes = zeroize::Zeroizing::new(
        std::fs::read(&path)
            .map_err(|e| format!("{}: {e} (run `patina-relay init` first)", path.display()))?,
    );
    Identity::from_file(&bytes)
}

fn init(config: &Config) -> Result<(), String> {
    let store = Store::open(&config.state_dir)?;
    let path = store.dir().join(IDENTITY_FILE);
    if path.exists() {
        println!(
            "identity exists: {}",
            load_identity(store.dir())?.fingerprint()
        );
        return Ok(());
    }
    let identity = Identity::generate()?;
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(&identity.to_file())
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("identity created: {}", identity.fingerprint());
    // Run by a service manager (the unit's ExecStartPre) the output lands in a log that
    // others may read: no code then; the operator asks for one when needed.
    if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        let code = store.new_admin_code_valid(config.admin.code_valid_secs)?;
        print_admin_code(&code, config.admin.code_valid_secs);
    } else {
        println!(
            "no admin code made (not run on a terminal, so it would end up in a log): run \
             `patina-relay admin-code` as the relay's user when you activate management"
        );
    }
    Ok(())
}

fn print_admin_code(code: &str, valid_secs: u64) {
    println!("one-time admin code (shown once, only its hash is stored): {code}");
    println!(
        "valid until {} (then refused: issue a new one)",
        log::utc(patina_relay::store::now().saturating_add(valid_secs))
    );
    println!(
        "enter it in Patina (Settings, Remote access, the relay, Activate management) to make \
         that device the relay's admin; `patina-relay admin-code` issues a new one"
    );
}

/// The read-only team commands: they read the state folder under its lock and verify the
/// log against the identity key. Team changes happen only in Patina, signed by a member.
fn team_command(config: &Config, args: &[String]) -> Result<(), String> {
    use patina_link::team::{verify_chain, Entry, MemberId, Role, State, Status};
    let identity = load_identity(&config.state_dir)?;
    let relay = identity.key().verifying_key();
    Store::open(&config.state_dir)?;
    let files = patina_relay::teamstore::TeamStore::open(&config.state_dir)?;
    let raw = files.load()?;
    let load = || -> Result<(State, Vec<Entry>), String> {
        patina_relay::team::verify_log(&relay, &raw)
            .map_err(|e| format!("{e}: the team log is damaged or was changed"))
    };
    let pending = |state: &State| -> Result<Vec<_>, String> {
        Ok(files
            .pending()?
            .into_iter()
            .filter(|p| {
                codes::parse_hex::<32>(&p.verifier)
                    .is_none_or(|v| state.status_of(&MemberId(v)).is_none())
            })
            .collect())
    };
    match args {
        [cmd] if cmd == "status" => {
            let (state, _) = load()?;
            let Some(genesis) = state.genesis_hash() else {
                println!("no team yet (management not activated; everything works as before)");
                match Store::open(&config.state_dir)?.admin_code_until()? {
                    Some(until) => println!("admin code open: until {}", log::utc(until)),
                    None => println!("admin code open: no (`patina-relay admin-code` issues one)"),
                }
                return Ok(());
            };
            println!("team active, genesis {}", codes::hex(&genesis[..16]));
            println!("log entries: {}", state.next_seq());
            let count = |f: &dyn Fn(Role, Status) -> bool| {
                state
                    .members()
                    .values()
                    .filter(|m| f(m.role, m.status))
                    .count()
            };
            println!(
                "members: {} admin(s), {} approver(s), {} member(s) active; {} blocked, {} removed",
                count(&|r, s| r == Role::Admin && s == Status::Active),
                count(&|r, s| r == Role::Approver && s == Status::Active),
                count(&|r, s| r == Role::Member && s == Status::Active),
                count(&|_, s| s == Status::Blocked),
                count(&|_, s| s == Status::Removed),
            );
            println!("folders: {}", state.folders().len());
            println!("objects: {} bytes", files.total_bytes()?);
            println!("waiting for approval: {}", pending(&state)?.len());
            Ok(())
        }
        [cmd, rest @ ..] if cmd == "log" && (rest.is_empty() || rest == ["--verify"]) => {
            let entries: Vec<Entry> = if rest.is_empty() {
                raw.iter()
                    .enumerate()
                    .map(|(i, b)| {
                        Entry::decode(b).map_err(|e| format!("team log entry {i}: {e:?}"))
                    })
                    .collect::<Result<_, _>>()?
            } else {
                let (_, entries) = load()?;
                verify_chain(&relay, &entries).map_err(|e| e.to_string())?;
                println!(
                    "verified: {} entries, every signature and rule",
                    entries.len()
                );
                entries
            };
            for e in &entries {
                println!(
                    "{}\t{}\t{}\t{}",
                    e.seq,
                    log::utc(e.time),
                    e.actor_id().short(),
                    describe(&e.action)
                );
            }
            Ok(())
        }
        [cmd] if cmd == "pending" => {
            let (state, _) = load()?;
            for p in pending(&state)? {
                println!(
                    "{}\t{}\tsince {}",
                    p.verifier.get(..16).unwrap_or(&p.verifier),
                    p.name,
                    log::utc(p.since)
                );
            }
            Ok(())
        }
        _ => Err(format!("unknown team command\n{USAGE}")),
    }
}

/// One log action as text (ids short, sealed names and keys left out).
fn describe(action: &patina_link::team::Action) -> String {
    use patina_link::team::Action;
    let hex16 = |id: &[u8]| codes::hex(id);
    match action {
        Action::Approve { member, name } => format!("approve {} {name:?}", member.short()),
        Action::SetRole { member, role } => format!("set-role {} {role:?}", member.short()),
        Action::Block { member } | Action::Unblock { member } | Action::Remove { member } => {
            format!("{} {}", action.kind(), member.short())
        }
        Action::SetFeatures { member, features } => format!(
            "set-features {} {:?}",
            member.map_or("default".into(), |m| m.short()),
            features
        ),
        Action::SetSettings { settings } | Action::Genesis { settings } => {
            format!("{} {settings:?}", action.kind())
        }
        Action::Invite {
            id,
            name,
            expires,
            uses,
        } => format!(
            "invite {} {name:?} until {} uses {uses}",
            hex16(id),
            log::utc(*expires)
        ),
        Action::Withdraw { id } => format!("withdraw {}", hex16(id)),
        Action::Folder {
            id, parent, epoch, ..
        } => format!(
            "folder {} parent {} epoch {epoch}",
            hex16(id),
            parent.map_or("-".into(), |p| hex16(&p))
        ),
        Action::Rights {
            folder,
            member,
            rights,
        } => {
            format!("rights {} {} {rights:?}", hex16(folder), member.short())
        }
        Action::FolderKey {
            folder,
            epoch,
            recipient,
            ..
        } => format!(
            "folder-key {} epoch {epoch} for {}",
            hex16(folder),
            recipient.short()
        ),
        Action::AdminByCode => "admin-by-code (made Admin with a relay admin code)".into(),
        Action::StorageKey { .. } => "storage-key".into(),
        Action::Bind { .. } => "bind (binding to a paired device)".into(),
    }
}

fn restore(config: &Config, file: &str, force: bool) -> Result<(), String> {
    let summary = backup::restore(&config.state_dir, Path::new(file), force, &config.storage)?;
    println!(
        "restored from {file}: {} log entries, {} objects, {} bytes; the identity key was \
         left as it is; an admin code is never restored (`patina-relay admin-code` issues one)",
        summary.log_entries, summary.objects, summary.bytes
    );
    Ok(())
}

fn parse_duration(text: &str) -> Option<u64> {
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit())?);
    let n: u64 = number.parse().ok()?;
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return None,
    };
    n.checked_mul(factor).filter(|&s| s > 0)
}

fn invite(config: &Config, mut rest: &[String]) -> Result<(), String> {
    let (mut name, mut valid, mut uses) = ("device".to_string(), 86_400, 1u32);
    while let [flag, value, tail @ ..] = rest {
        match flag.as_str() {
            "--name" => name = value.clone(),
            "--valid" => valid = parse_duration(value).ok_or("bad --valid")?,
            "--uses" => uses = value.parse().map_err(|_| "bad --uses")?,
            _ => return Err(format!("unknown option {flag}")),
        }
        rest = tail;
    }
    if !rest.is_empty() {
        return Err(format!("unknown option {}", rest[0]));
    }
    if config.access_keys.iter().any(|k| k.id == name) {
        return Err(format!(
            "{name} names an access key in the config file: choose another --name"
        ));
    }
    let identity = load_identity(&config.state_dir)?;
    let code = Store::open(&config.state_dir)?.invite(&name, valid, uses)?;
    let mode = match config.listen.mode {
        Mode::Tls => "tls",
        Mode::Wss => "wss",
        Mode::Ws => "proxy",
    };
    println!("invitation code: {}", code.as_str());
    let hash = codes::hex(&codes::invite_hash(&code).expect("own code"));
    println!("invitation id (for withdraw): {}", &hash[..12]);
    println!("relay fingerprint: {}", identity.fingerprint());
    println!(
        "valid for {} uses until {}",
        uses,
        log::utc(patina_relay::store::now().saturating_add(valid))
    );
    if let Some(public) = &config.public_address {
        println!(
            "for Patina: patina-relay://{public}?mode={mode}&fp={}&code={}",
            identity.fingerprint().replace(':', ""),
            code.as_str()
        );
    }
    Ok(())
}

fn new_key(id: &str) -> Result<(), String> {
    if !codes::valid_id(id) {
        return Err("ids: 1 to 32 letters, digits, '-', '_' or '.'".into());
    }
    let key = patina_link::AccessKey::generate().map_err(|e| format!("random: {e:?}"))?;
    println!(
        "access key for the device (shown once, not stored here): {}",
        key.to_code().as_str()
    );
    println!(
        "add to the config file (not a secret):\n\n[[access_keys]]\nid = \"{id}\"\nverifier = \"{}\"",
        codes::hex(&key.verifier())
    );
    Ok(())
}

fn list_keys(config: &Config) -> Result<(), String> {
    for key in &config.access_keys {
        println!("{}\tconfig", key.id);
    }
    let data = Store::open(&config.state_dir)?.read()?;
    for key in data.keys {
        println!("{}\tinvitation, since {}", key.id, log::utc(key.created));
    }
    println!("{} open invitation(s)", data.invites.len());
    Ok(())
}

fn serve(config: Config) -> Result<(), String> {
    let identity = load_identity(&config.state_dir)?;
    let store = Store::open(&config.state_dir)?;
    // Held until the relay ends: `restore` refuses while it is held.
    let _serving = patina_relay::store::serve_lock(&config.state_dir)?
        .ok_or("another patina-relay serves this state folder")?;
    // A restore that was cut off after its commit point is finished first.
    backup::finish_restore(&config.state_dir)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime: {e}"))?;
    runtime.block_on(async move {
        let listener = server::bind(&config.listen)
            .map_err(|e| format!("cannot listen on {}: {e}", config.listen.address))?;
        let relay = Arc::new(Relay::new(config, identity, store, log::stderr())?);
        let shutdown = async {
            let mut term =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("SIGTERM handler");
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
        };
        relay.serve(listener, shutdown).await;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn durations() {
        assert_eq!(super::parse_duration("90s"), Some(90));
        assert_eq!(super::parse_duration("24h"), Some(86_400));
        assert_eq!(super::parse_duration("7d"), Some(604_800));
        assert_eq!(super::parse_duration("0h"), None);
        assert_eq!(super::parse_duration("5"), None);
        assert_eq!(super::parse_duration("h"), None);
    }
}
