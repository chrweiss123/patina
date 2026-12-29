//! The commands of the program, run as a user would.

use std::path::Path;
use std::process::Command;

fn run(config: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_patina-relay"))
        .arg("--config")
        .arg(config)
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn init_invite_keys_and_revoke() {
    let dir = std::env::temp_dir().join(format!("patina-relay-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("relay.toml");
    std::fs::write(
        &config,
        format!(
            "state_dir = \"state\"\npublic_address = \"relay.example.org:7443\"\n\
             [listen]\naddress = \"127.0.0.1:7443\"\n\
             [[access_keys]]\nid = \"desk\"\nverifier = \"{}\"\n",
            "ab".repeat(32)
        ),
    )
    .unwrap();

    let (ok, text) = run(&config, &["invite"]);
    assert!(
        !ok && text.contains("run `patina-relay init` first"),
        "{text}"
    );
    let (ok, text) = run(&config, &["init"]);
    assert!(ok && text.starts_with("identity created: "), "{text}");
    let (_, fingerprint) = run(&config, &["fingerprint"]);
    let (ok, text) = run(&config, &["init"]);
    assert!(ok && text.contains(fingerprint.trim()), "{text}");

    let (ok, text) = run(&config, &["invite", "--name", "laptop", "--valid", "2h"]);
    assert!(ok, "{text}");
    assert!(text.contains("for Patina: patina-relay://relay.example.org:7443?mode=tls&fp="));
    let id = text
        .lines()
        .find_map(|l| l.strip_prefix("invitation id (for withdraw): "))
        .unwrap()
        .to_string();
    let (_, keys) = run(&config, &["keys"]);
    assert!(keys.contains("1 open invitation(s)"), "{keys}");
    // A validity near the end of time is printed, not overflowed.
    let (ok, text) = run(&config, &["invite", "--valid", "213503982334601d"]);
    assert!(ok && text.contains("valid for 1 uses until "), "{text}");

    // Open invitations are listed by id and can be withdrawn.
    let (ok, list) = run(&config, &["invites"]);
    assert!(
        ok && list.contains(&format!("{id}\tlaptop\t1 use(s) left")),
        "{list}"
    );
    let (ok, text) = run(&config, &["withdraw", &id]);
    assert!(ok, "{text}");
    let (ok, text) = run(&config, &["withdraw", &id]);
    assert!(!ok && text.contains("no open invitation"), "{text}");
    let (_, list) = run(&config, &["invites"]);
    assert!(!list.contains("laptop"), "{list}");

    // An invitation may not carry the id of a key in the config file.
    let (ok, text) = run(&config, &["invite", "--name", "desk"]);
    assert!(!ok && text.contains("config file"), "{text}");

    let (ok, text) = run(&config, &["key", "new", "pc"]);
    assert!(
        ok && text.contains("[[access_keys]]\nid = \"pc\"\nverifier = \""),
        "{text}"
    );
    let (ok, _) = run(&config, &["key", "new", "bad id"]);
    assert!(!ok);
    let (ok, text) = run(&config, &["revoke", "nobody"]);
    assert!(!ok && text.contains("no access key nobody"));
    let (ok, _) = run(&config, &["--frobnicate"]);
    assert!(!ok);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_old_config_allowing_classical_tls_does_not_start() {
    let dir = std::env::temp_dir().join(format!("patina-relay-cli-pq-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("relay.toml");
    std::fs::write(
        &config,
        "state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:0\"\npq_only = false\n",
    )
    .unwrap();
    let (ok, text) = run(&config, &["serve"]);
    assert!(
        !ok && text.contains("pq_only = false is no longer supported"),
        "{text}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// The admin code printed by `init` or `admin-code`.
fn admin_code(text: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix("one-time admin code (shown once, only its hash is stored): "))
        .unwrap_or_else(|| panic!("no admin code in {text}"))
        .to_string()
}

#[test]
fn admin_codes_backup_and_restore() {
    let dir = std::env::temp_dir().join(format!("patina-relay-cli-admin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("relay.toml");
    std::fs::write(
        &config,
        "state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:7443\"\n",
    )
    .unwrap();
    let (ok, text) = run(&config, &["admin-code"]);
    assert!(
        !ok && text.contains("run `patina-relay init` first"),
        "{text}"
    );
    // Not on a terminal (as under systemd, where the output lands in the journal): no code.
    let (ok, text) = run(&config, &["init"]);
    assert!(
        ok && text.contains("no admin code made") && !text.contains("one-time admin code"),
        "{text}"
    );
    let store = std::fs::read_to_string(dir.join("state/store.json")).unwrap_or_default();
    assert!(!store.contains("admin_code"), "{store}");
    let (ok, text) = run(&config, &["admin-code"]);
    assert!(ok && text.contains("valid until "), "{text}");
    assert!(!text.contains("previous unused admin code"), "{text}");
    let first = admin_code(&text);
    assert_eq!(first.len(), 29);
    let store = std::fs::read_to_string(dir.join("state/store.json")).unwrap();
    assert!(
        store.contains("admin_code_expires") && !store.contains(&first),
        "{store}"
    );
    // A second init keeps the identity and issues no code.
    let (ok, text) = run(&config, &["init"]);
    assert!(ok && !text.contains("admin code"), "{text}");
    let (ok, text) = run(&config, &["admin-code"]);
    assert!(ok && text.contains("previous unused admin code"), "{text}");
    assert_ne!(admin_code(&text), first);

    let (ok, text) = run(&config, &["invite", "--name", "laptop"]);
    assert!(ok, "{text}");
    let backup = dir.join("relay.backup");
    let (ok, text) = run(&config, &["backup", backup.to_str().unwrap()]);
    assert!(
        ok && text.contains("not in the backup: the identity key"),
        "{text}"
    );
    assert!(!text.contains("left out"), "{text}");
    // A damaged object file is left out with a warning that names it; the backup still works
    // (and restores, see backup.rs).
    let objects = dir.join("state/team/objects").join("11".repeat(16));
    std::os::unix::fs::DirBuilderExt::mode(std::fs::DirBuilder::new().recursive(true), 0o700)
        .create(&objects)
        .unwrap();
    std::fs::write(objects.join("22".repeat(16)), b"garbage").unwrap();
    let damaged = dir.join("damaged.backup");
    let (ok, text) = run(&config, &["backup", damaged.to_str().unwrap()]);
    let name = format!("team/objects/{}/{}", "11".repeat(16), "22".repeat(16));
    assert!(
        ok && text.contains(", 0 objects, ")
            && text.contains("left out: 1 damaged object file(s)")
            && text.contains(&format!("warning: {name} left out of the backup")),
        "{text}"
    );

    // Into the same, used state folder: only with --force.
    let (ok, text) = run(&config, &["restore", backup.to_str().unwrap()]);
    assert!(!ok && text.contains("--force"), "{text}");
    let (ok, text) = run(&config, &["restore", backup.to_str().unwrap(), "--force"]);
    assert!(ok && text.contains("restored from"), "{text}");
    let (_, list) = run(&config, &["invites"]);
    assert!(list.contains("laptop"), "{list}");
    // The backup's admin code is not restored: it may have been used since.
    let (ok, text) = run(&config, &["team", "status"]);
    assert!(ok && text.contains("admin code open: no"), "{text}");
    let (ok, _) = run(&config, &["restore", backup.to_str().unwrap(), "--forse"]);
    assert!(!ok);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn team_commands_read_and_verify_the_log() {
    use patina_link::team::{genesis_prev, relay_fingerprint, Action, Proposal, Settings};
    let dir = std::env::temp_dir().join(format!("patina-relay-cli-team-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("relay.toml");
    std::fs::write(
        &config,
        "state_dir = \"state\"\n[listen]\naddress = \"127.0.0.1:7443\"\n",
    )
    .unwrap();
    let (ok, text) = run(&config, &["init"]);
    assert!(ok, "{text}");
    let (ok, text) = run(&config, &["team", "status"]);
    assert!(ok && text.contains("no team yet"), "{text}");

    // A genesis signed by a device, countersigned with the relay's identity.
    let state = dir.join("state");
    let identity = patina_relay::identity::Identity::from_file(
        &std::fs::read(state.join(patina_relay::identity::IDENTITY_FILE)).unwrap(),
    )
    .unwrap();
    let relay = identity.key().verifying_key();
    let device = patina_link::AccessKey::generate().unwrap();
    let entry = Proposal::sign_as_actor(
        &device,
        &relay_fingerprint(&relay),
        0,
        genesis_prev(&relay),
        patina_relay::store::now(),
        Action::Genesis {
            settings: Settings::default(),
        },
    )
    .unwrap()
    .countersign(identity.key())
    .unwrap();
    let team = patina_relay::teamstore::TeamStore::open(&state).unwrap();
    team.append(&entry.encode()).unwrap();
    team.add_pending(&[7; 32], "tablet").unwrap();

    let (ok, text) = run(&config, &["team", "status"]);
    assert!(
        ok && text.contains("team active") && text.contains("1 admin(s)"),
        "{text}"
    );
    assert!(text.contains("waiting for approval: 1"), "{text}");
    let (ok, text) = run(&config, &["team", "log", "--verify"]);
    assert!(ok && text.contains("verified: 1 entries"), "{text}");
    assert!(text.contains("genesis"), "{text}");
    let (ok, text) = run(&config, &["team", "pending"]);
    assert!(ok && text.contains("tablet"), "{text}");
    let (ok, _) = run(&config, &["team", "approve"]);
    assert!(!ok, "the CLI does not change the team");

    // One flipped bit: refused, with the reason.
    let path = state.join("team/log.bin");
    let mut log = std::fs::read(&path).unwrap();
    let at = log.len() - 100;
    log[at] ^= 1;
    std::fs::write(&path, &log).unwrap();
    let (ok, text) = run(&config, &["team", "log", "--verify"]);
    assert!(!ok && text.contains("damaged or was changed"), "{text}");
    let (ok, text) = run(&config, &["team", "status"]);
    assert!(!ok && text.contains("damaged or was changed"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}
