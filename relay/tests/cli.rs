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
    let (_, keys) = run(&config, &["keys"]);
    assert!(keys.contains("1 open invitation(s)"), "{keys}");
    // A validity near the end of time is printed, not overflowed.
    let (ok, text) = run(&config, &["invite", "--valid", "213503982334601d"]);
    assert!(ok && text.contains("valid for 1 uses until "), "{text}");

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
