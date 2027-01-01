// SPDX-License-Identifier: GPL-3.0-or-later
//! The system keyring for the API tokens of plugins: the Secret Service on the session bus
//! (GNOME Keyring, KWallet, KeePassXC …), through the `secret-service` crate, with an encrypted
//! session (Diffie-Hellman). Patina keeps tokens nowhere else.
//!
//! One item per plugin, with the attributes of [`SCHEMA`]: the plugin's name and the key it was
//! signed with (`secret::key_attr`), so a plugin of another key does not get the token. Reading
//! never asks the user to unlock the keyring (it runs for background requests); saving, removing
//! and "Unlock" may, as they follow a click. A new connection for every operation, on the
//! background thread that needs it.
//!
//! The password filler reads items of any application through the same connection
//! (`modules/filler/keyring.rs`).
//!
//! Tests never reach the user's session bus: the session keyring is not compiled into them, they
//! use a private bus with a keyring daemon of their own (`Keyring::at`).

use std::collections::HashMap;

use secret_service::blocking::SecretService;
use secret_service::EncryptionType;

use crate::i18n::tr;
use crate::plugin::secret::{SecretError, SecretStore, Token, TokenState};

/// The schema of Patina's items (the `xdg:schema` attribute).
pub(crate) const SCHEMA: &str = "io.github.chrweiss123.Patina.PluginToken";
const CONTENT_TYPE: &str = "text/plain";

/// The Secret Service of the session (tests: of a private bus).
pub struct Keyring {
    #[cfg(test)]
    address: String,
}

impl Keyring {
    /// The keyring of the user's session.
    #[cfg(not(test))]
    pub fn session() -> Keyring {
        Keyring {}
    }

    /// Tests: the keyring on the bus at `address`.
    #[cfg(test)]
    pub fn at(address: &str) -> Keyring {
        Keyring {
            address: address.to_owned(),
        }
    }

    /// A connection for one operation (the service is borrowed by what it returns, so the
    /// caller picks the lifetime).
    #[cfg(not(test))]
    pub(crate) fn connect<'a>(&self) -> Result<SecretService<'a>, SecretError> {
        SecretService::connect(EncryptionType::Dh).map_err(store_error)
    }

    #[cfg(test)]
    pub(crate) fn connect<'a>(&self) -> Result<SecretService<'a>, SecretError> {
        let connection =
            zbus::block_on(zbus::connection::Builder::address(self.address.as_str()).build())
                .map_err(|error| store_error(error.into()))?;
        SecretService::connect_with_existing(EncryptionType::Dh, connection).map_err(store_error)
    }
}

/// The attributes of the token of `plugin` for `key` (without `key`: of every key).
fn attributes<'a>(plugin: &'a str, key: Option<&'a str>) -> HashMap<&'a str, &'a str> {
    let mut map = HashMap::from([
        ("xdg:schema", SCHEMA),
        ("application", "patina"),
        ("patina-plugin", plugin),
    ]);
    if let Some(key) = key {
        map.insert("patina-plugin-key", key);
    }
    map
}

/// The bus answered that nobody offers the Secret Service (or the bus went away).
fn missing(error: &zbus::fdo::Error) -> bool {
    use zbus::fdo::Error as Fdo;
    matches!(
        error,
        Fdo::ServiceUnknown(_) | Fdo::NameHasNoOwner(_) | Fdo::NoServer(_) | Fdo::Disconnected(_)
    )
}

/// Removes every item of `plugin` (with any key) but the one at `keep`. A locked item cannot be
/// deleted, so the locked ones are unlocked first: that asks the user, which is why only user
/// actions remove tokens. Nothing is asked when the plugin has no locked item.
fn remove_all<'a>(
    service: &'a SecretService<'a>,
    plugin: &str,
    keep: Option<&zbus::OwnedObjectPath>,
) -> Result<(), SecretError> {
    let found = service
        .search_items(attributes(plugin, None))
        .map_err(store_error)?;
    let goes = |path: &zbus::OwnedObjectPath| keep != Some(path);
    let locked: Vec<_> = found
        .locked
        .iter()
        .filter(|item| goes(&item.item_path))
        .collect();
    if !locked.is_empty() {
        service.unlock_all(&locked).map_err(store_error)?;
    }
    for item in found.unlocked.iter().chain(&found.locked) {
        if goes(&item.item_path) {
            item.delete().map_err(store_error)?;
        }
    }
    Ok(())
}

/// What a failure of the Secret Service means for Patina.
pub(crate) fn store_error(error: secret_service::Error) -> SecretError {
    match error {
        secret_service::Error::Unavailable => SecretError::Unavailable,
        secret_service::Error::Locked => SecretError::Locked,
        secret_service::Error::ZbusFdo(fdo) if missing(&fdo) => SecretError::Unavailable,
        secret_service::Error::Zbus(zbus::Error::FDO(fdo)) if missing(&fdo) => {
            SecretError::Unavailable
        }
        // No bus to connect to, or not one that talks to us.
        secret_service::Error::Zbus(
            zbus::Error::Connection(..)
            | zbus::Error::InputOutput(_)
            | zbus::Error::Address(_)
            | zbus::Error::Handshake(_),
        ) => SecretError::Unavailable,
        secret_service::Error::Prompt | secret_service::Error::PromptDisconnected => {
            SecretError::Failed(tr("The keyring's question was cancelled.").to_owned())
        }
        other => SecretError::Failed(other.to_string()),
    }
}

impl SecretStore for Keyring {
    fn get(&self, plugin: &str, key: &str) -> Result<Option<Token>, SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(plugin, Some(key)))
            .map_err(store_error)?;
        let Some(item) = found.unlocked.first() else {
            return if found.locked.is_empty() {
                Ok(None)
            } else {
                Err(SecretError::Locked)
            };
        };
        let secret = item.get_secret().map_err(store_error)?;
        // Only what could have been saved: anything else is not sent anywhere.
        std::str::from_utf8(&secret)
            .ok()
            .and_then(Token::new)
            .map(Some)
            .ok_or_else(|| SecretError::Failed(tr("The saved token is not valid.").to_owned()))
    }

    fn state(&self, plugin: &str, key: &str) -> Result<TokenState, SecretError> {
        let service = self.connect()?;
        let found = service
            .search_items(attributes(plugin, Some(key)))
            .map_err(store_error)?;
        Ok(match (found.unlocked.is_empty(), found.locked.is_empty()) {
            (false, _) => TokenState::Set,
            (true, false) => TokenState::Locked,
            (true, true) => TokenState::NotSet,
        })
    }

    fn set(&self, plugin: &str, key: &str, label: &str, token: &Token) -> Result<(), SecretError> {
        let service = self.connect()?;
        let collection = service
            .get_default_collection()
            .map_err(|error| match error {
                secret_service::Error::NoResult => {
                    SecretError::Failed(tr("The keyring has no default collection.").to_owned())
                }
                other => store_error(other),
            })?;
        // Asks the user only while the collection is locked.
        collection.unlock().map_err(store_error)?;
        // The new token first (it replaces an item with the same attributes): when the keyring
        // cannot create it, the token saved before stays.
        let created = collection
            .create_item(
                label,
                attributes(plugin, Some(key)),
                token.expose().as_bytes(),
                true,
                CONTENT_TYPE,
            )
            .map_err(store_error)?;
        // Then, in its place, every other token the plugin had (of another key, or a copy a
        // keyring that does not replace items kept).
        remove_all(&service, plugin, Some(&created.item_path))
    }

    fn delete(&self, plugin: &str) -> Result<(), SecretError> {
        let service = self.connect()?;
        remove_all(&service, plugin, None)
    }
}

/// The private keyring of the tests: a D-Bus daemon of their own and a GNOME Keyring daemon on it,
/// both in a temporary folder with nothing of the user's environment. Skipped where the programs
/// are missing, unless `PATINA_TEST_KEYRING=required` (CI).
#[cfg(test)]
pub(crate) mod tests {
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use super::*;
    use crate::test_dir::TempDir;

    /// The daemons; killed and waited for when dropped (also when a test fails).
    pub(crate) struct Bus {
        pub(crate) address: String,
        children: Vec<Child>,
        dir: TempDir,
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            for child in self.children.iter_mut().rev() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    fn program(name: &str) -> Option<PathBuf> {
        ["/usr/bin", "/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(name))
            .find(|path| path.is_file())
    }

    fn required() -> bool {
        std::env::var("PATINA_TEST_KEYRING").is_ok_and(|value| value == "required")
    }

    /// A folder of the test (0700).
    fn folder(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::DirBuilderExt;
        let path = dir.join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("a test folder");
        path
    }

    /// A private bus, with the keyring daemon on it when `keyring`; `None` when the programs are
    /// missing (and not required).
    pub(crate) fn start(keyring: bool) -> Option<Bus> {
        let (Some(dbus), Some(gnome)) = (program("dbus-daemon"), program("gnome-keyring-daemon"))
        else {
            assert!(
                !required(),
                "PATINA_TEST_KEYRING=required, but dbus-daemon or gnome-keyring-daemon is missing"
            );
            eprintln!("skipped: dbus-daemon or gnome-keyring-daemon is not installed");
            return None;
        };
        let dir = TempDir::new();
        let socket = dir.join("bus");
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
                 \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
                 <busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>\
                 <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>\n",
                socket.display()
            ),
        )
        .expect("the bus configuration");
        let home = folder(&dir, "home");
        let mut bus = Bus {
            address: format!("unix:path={}", socket.display()),
            children: Vec::new(),
            dir,
        };
        assert!(
            bus.address.contains(&*bus.dir.to_string_lossy()),
            "a bus of the test"
        );
        let daemon = Command::new(dbus)
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile"])
            .env_clear()
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .expect("dbus-daemon starts");
        bus.children.push(daemon);
        wait_for("the private bus", || socket.exists());
        if keyring {
            let runtime = folder(&bus.dir, "run");
            let control = folder(&bus.dir, "control");
            let mut daemon = Command::new(gnome)
                .args(["--foreground", "--components=secrets", "--unlock"])
                .arg(format!("--control-directory={}", control.display()))
                .env_clear()
                .env("DBUS_SESSION_BUS_ADDRESS", &bus.address)
                .env("HOME", &home)
                .env("XDG_DATA_HOME", folder(&bus.dir, "data"))
                .env("XDG_CONFIG_HOME", folder(&bus.dir, "config"))
                .env("XDG_CACHE_HOME", folder(&bus.dir, "cache"))
                .env("XDG_RUNTIME_DIR", &runtime)
                .env("PATH", "/usr/bin:/bin")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .expect("gnome-keyring-daemon starts");
            // The password of the new login keyring, which it creates and unlocks.
            if let Some(mut stdin) = daemon.stdin.take() {
                let _ = stdin.write_all(b"test-password");
            }
            bus.children.push(daemon);
            let keyring = Keyring::at(&bus.address);
            wait_for("the keyring on the private bus", || unlocked(&keyring));
        }
        Some(bus)
    }

    /// The login keyring is there and unlocked (the daemon is up).
    fn unlocked(keyring: &Keyring) -> bool {
        let Ok(service) = keyring.connect() else {
            return false;
        };
        let locked = service
            .get_default_collection()
            .and_then(|collection| collection.is_locked());
        locked.is_ok_and(|locked| !locked)
    }

    fn wait_for(what: &str, ready: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(10);
        while !ready() {
            assert!(Instant::now() < until, "{what} did not come up");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The attributes of 1.0: a changed name would lose every token saved before an upgrade.
    #[test]
    fn the_item_attributes_stay_those_of_1_0() {
        assert_eq!(
            attributes("alarm-feed/api-key", Some("unsigned")),
            HashMap::from([
                ("xdg:schema", "io.github.chrweiss123.Patina.PluginToken"),
                ("application", "patina"),
                ("patina-plugin", "alarm-feed/api-key"),
                ("patina-plugin-key", "unsigned"),
            ])
        );
    }

    /// The first start of 3.0 renames the folders of 2.x and nothing in the keyring: every kind
    /// of item keeps its schema, so what 2.x saved is found by the code that reads it (a plugin
    /// token of a plugin with the same name and key, a relay's access, the identity and pairing
    /// secrets of a device, the keys of a VPN profile). Items of what 3.0 does not read (a relay
    /// or plugin of 2.x nobody registers again) stay in the keyring until the user removes them
    /// there; Patina never deletes an item it did not make for the thing in use.
    #[test]
    fn the_schemas_of_every_keyring_item_of_2x_are_unchanged() {
        use crate::modules::{relay, tunnels};
        assert_eq!(
            [
                SCHEMA,
                relay::paths::access::SCHEMA,
                relay::team::keys::SCHEMA,
                relay::devices::keys::IDENTITY_SCHEMA,
                relay::devices::keys::PAIR_SCHEMA,
                tunnels::vpn::keys::SCHEMA,
            ],
            [
                "io.github.chrweiss123.Patina.PluginToken",
                "io.github.chrweiss123.Patina.RelayAccess",
                "io.github.chrweiss123.Patina.RelayTeam",
                "io.github.chrweiss123.Patina.RemoteIdentity",
                "io.github.chrweiss123.Patina.RemotePairSecret",
                "io.github.chrweiss123.Patina.VpnKeys",
            ]
        );
    }

    #[test]
    fn a_token_is_kept_per_plugin_and_key_and_removed_with_it() {
        let Some(bus) = start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        let token = Token::new("tok3n-1").unwrap();
        assert_eq!(keyring.state("alarm-feed", "K"), Ok(TokenState::NotSet));
        assert_eq!(keyring.get("alarm-feed", "K"), Ok(None));
        keyring
            .set(
                "alarm-feed",
                "K",
                "Patina plugin “Alarm feed”: API token",
                &token,
            )
            .unwrap();
        assert_eq!(keyring.state("alarm-feed", "K"), Ok(TokenState::Set));
        assert_eq!(keyring.get("alarm-feed", "K"), Ok(Some(token)));
        // Saved again: one item, the new token.
        let newer = Token::new("tok3n-2").unwrap();
        keyring.set("alarm-feed", "K", "label", &newer).unwrap();
        assert_eq!(keyring.get("alarm-feed", "K"), Ok(Some(newer)));
        let service = keyring.connect().unwrap();
        let all = service
            .search_items(attributes("alarm-feed", None))
            .unwrap();
        assert_eq!(all.unlocked.len() + all.locked.len(), 1);
        // Another plugin, another key: nothing.
        assert_eq!(keyring.get("alarm-hint", "K"), Ok(None));
        assert_eq!(keyring.get("alarm-feed", "other-key"), Ok(None));
        // Saved for another key: the new item is created first, then the old one goes; the new
        // one stays (the only item).
        let other = Token::new("tok3n-k2").unwrap();
        keyring.set("alarm-feed", "K2", "label", &other).unwrap();
        assert_eq!(keyring.get("alarm-feed", "K2"), Ok(Some(other.clone())));
        assert_eq!(keyring.get("alarm-feed", "K"), Ok(None));
        let all = service
            .search_items(attributes("alarm-feed", None))
            .unwrap();
        assert_eq!(all.unlocked.len() + all.locked.len(), 1);
        // Saved again for the same key: still one item, the newest token.
        keyring.set("alarm-feed", "K2", "label", &other).unwrap();
        assert_eq!(keyring.get("alarm-feed", "K2"), Ok(Some(other)));
        let all = service
            .search_items(attributes("alarm-feed", None))
            .unwrap();
        assert_eq!(all.unlocked.len() + all.locked.len(), 1);
        keyring.delete("alarm-feed").unwrap();
        assert_eq!(keyring.state("alarm-feed", "K"), Ok(TokenState::NotSet));
        // A locked keyring: reading says so and never asks to unlock (that would be a prompt).
        let token = Token::new("tok3n-3").unwrap();
        keyring.set("alarm-feed", "K", "label", &token).unwrap();
        service.get_default_collection().unwrap().lock().unwrap();
        assert_eq!(keyring.get("alarm-feed", "K"), Err(SecretError::Locked));
        assert_eq!(keyring.state("alarm-feed", "K"), Ok(TokenState::Locked));
        assert!(!unlocked(&keyring), "still locked after reading");
        // Removing or saving a token (user actions) asks to unlock it rather than failing as
        // locked. Nobody answers here: the question is dismissed or still waits.
        let removed = asks(&bus.address, |keyring| keyring.delete("alarm-feed"));
        assert_ne!(removed, Some(Err(SecretError::Locked)));
        let token = Token::new("tok3n-4").unwrap();
        let saved = asks(&bus.address, move |keyring| {
            keyring.set("alarm-feed", "K", "label", &token)
        });
        assert_ne!(saved, Some(Err(SecretError::Locked)));
    }

    /// Runs `operation` on a thread of its own for at most 5 s; `None`: it still waits (for an
    /// answer to the keyring's question, which nobody gives in the tests).
    fn asks(
        address: &str,
        operation: impl FnOnce(&Keyring) -> Result<(), SecretError> + Send + 'static,
    ) -> Option<Result<(), SecretError>> {
        let keyring = Keyring::at(address);
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = done.send(operation(&keyring));
        });
        result.recv_timeout(Duration::from_secs(5)).ok()
    }

    #[test]
    fn the_password_filler_finds_labels_and_reads_a_secret_only_when_asked() {
        use crate::modules::filler::password::{self as password, PasswordStore, Target};
        let Some(bus) = start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        let service = keyring.connect().unwrap();
        let collection = service.get_default_collection().unwrap();
        collection
            .create_item(
                "root@db01",
                HashMap::from([("patina-host", "db01"), ("patina-user", "root")]),
                b"s3cret-db01",
                true,
                CONTENT_TYPE,
            )
            .unwrap();
        collection
            .create_item(
                "KeePassXC entry",
                HashMap::from([("UserName", "root"), ("URL", "ssh://db01:22")]),
                b"s3cret-kp",
                true,
                CONTENT_TYPE,
            )
            .unwrap();
        let target = Target::Login {
            host: "db01".into(),
            user: Some("root".into()),
        };
        let found = password::find(&keyring, &target).unwrap();
        let labels: Vec<_> = found.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, ["root@db01", "KeePassXC entry"]);
        let secret = keyring.secret(&found.choices[0].id).unwrap();
        assert_eq!(secret.expose(), b"s3cret-db01");
        // Locked: listed as locked, no labels, and reading the secret says so without asking.
        collection.lock().unwrap();
        let found = password::find(&keyring, &target).unwrap();
        assert!(found.choices.is_empty());
        assert_eq!(found.locked.len(), 1);
        assert_eq!(
            keyring.secret(&found.locked[0]).err(),
            Some(SecretError::Locked)
        );
        assert!(!unlocked(&keyring), "still locked after the search");
    }

    #[test]
    fn a_bus_without_a_keyring_is_no_keyring() {
        let Some(bus) = start(false) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        assert_eq!(
            keyring.state("alarm-feed", "K"),
            Err(SecretError::Unavailable)
        );
        assert_eq!(
            keyring.get("alarm-feed", "K"),
            Err(SecretError::Unavailable)
        );
        let gone = Keyring::at(&format!("unix:path={}", bus.dir.join("nobody").display()));
        assert_eq!(gone.state("alarm-feed", "K"), Err(SecretError::Unavailable));
    }
}
