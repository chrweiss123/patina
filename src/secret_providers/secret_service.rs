// SPDX-License-Identifier: GPL-3.0-or-later
//! The Secret Service as a read-only provider: every collection of the session's keyring
//! (GNOME Keyring, KWallet, KeePassXC with its Secret Service integration on).
//!
//! Listing reads labels and attributes of the unlocked collections and names the locked ones;
//! reading a value never asks to unlock anything (a locked item is [`ProviderError::Locked`]).
//! Only [`SecretServiceProvider::unlock`], called on the user's request, makes the keyring ask
//! (KeePassXC shows its own unlock dialog). Nothing is written, created or deleted.
//!
//! Patina's own items (the plugin tokens, `xdg:schema` starting with `io.github.chrweiss123.
//! Patina.`) are left out: they belong to Patina's plugins, not to the user's list.
//!
//! The bus is behind [`ServiceBus`], so the tests need no D-Bus; [`crate::keyring::Keyring`]
//! is the real one (the same connection as the plugin tokens and the password filler).

use std::collections::HashMap;

use super::{
    EntryRef, Listing, LockedPart, ProviderEntry, ProviderError, ProviderState, Secret,
    SecretProvider, MAX_ENTRIES,
};
use crate::plugin::secret::SecretError;

/// The object paths of collections and items all start here.
const COLLECTIONS: &str = "/org/freedesktop/secrets/collection/";

/// Items of these schemas are Patina's own and never listed.
const OWN_SCHEMA_PREFIX: &str = "io.github.chrweiss123.Patina.";

/// Attributes that name the user of an item, best first (KeePassXC, libsecret programs,
/// browsers, Patina's password filler).
const USER_ATTRIBUTES: &[&str] = &[
    "UserName",
    "username",
    "user",
    "login",
    "account",
    "username_value",
    "patina-user",
];

/// Attributes that name where an item is used, best first.
const URL_ATTRIBUTES: &[&str] = &[
    "URL",
    "url",
    "uri",
    "origin_url",
    "server",
    "host",
    "patina-host",
    "service",
];

/// A collection as the bus reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusCollection {
    pub path: String,
    pub label: String,
    pub locked: bool,
}

/// An item of an unlocked collection, without its secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusItem {
    pub path: String,
    pub label: String,
    pub attributes: HashMap<String, String>,
}

/// What the provider needs of the Secret Service.
pub trait ServiceBus: Send + Sync {
    fn collections(&self) -> Result<Vec<BusCollection>, ProviderError>;
    /// The items of an unlocked collection.
    fn items(&self, collection: &str) -> Result<Vec<BusItem>, ProviderError>;
    /// The secret of an item; [`ProviderError::Locked`] when it is locked, never a prompt.
    fn secret(&self, item: &str) -> Result<Secret, ProviderError>;
    /// Unlocks a collection: the keyring may ask the user.
    fn unlock(&self, collection: &str) -> Result<(), ProviderError>;
}

/// The Secret Service provider.
pub struct SecretServiceProvider<B: ServiceBus> {
    bus: B,
}

impl<B: ServiceBus> SecretServiceProvider<B> {
    pub fn new(bus: B) -> Self {
        SecretServiceProvider { bus }
    }

    /// Unlocks the locked collection `part` (from [`Listing::locked`]). Only on the user's
    /// request: the keyring (or KeePassXC) asks for its password.
    pub fn unlock(&self, part: &EntryRef) -> Result<(), ProviderError> {
        let path = checked_path(part.as_str())?;
        let known = self.bus.collections()?;
        if !known.iter().any(|collection| collection.path == path) {
            return Err(ProviderError::NotFound);
        }
        self.bus.unlock(path)
    }
}

/// `path` if it is a collection or item path of the Secret Service (`/org/freedesktop/secrets/
/// collection/…`, only the characters of a D-Bus object path, no empty element).
fn checked_path(path: &str) -> Result<&str, ProviderError> {
    let rest = path
        .strip_prefix(COLLECTIONS)
        .ok_or(ProviderError::NotFound)?;
    let valid = !rest.is_empty()
        && path.len() <= 512
        && rest.split('/').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
    if valid {
        Ok(path)
    } else {
        Err(ProviderError::NotFound)
    }
}

/// The first attribute of `names` that `item` has with a value.
fn attribute<'a>(item: &'a BusItem, names: &[&str]) -> &'a str {
    names
        .iter()
        .find_map(|name| item.attributes.get(*name).filter(|value| !value.is_empty()))
        .map_or("", String::as_str)
}

fn own_item(item: &BusItem) -> bool {
    item.attributes
        .get("xdg:schema")
        .is_some_and(|schema| schema.starts_with(OWN_SCHEMA_PREFIX))
}

impl<B: ServiceBus> SecretProvider for SecretServiceProvider<B> {
    fn id(&self) -> String {
        "secret-service".to_owned()
    }

    fn label(&self) -> String {
        crate::i18n::tr("System keyring (Secret Service)").to_owned()
    }

    fn state(&self) -> ProviderState {
        match self.bus.collections() {
            Err(_) => ProviderState::Missing,
            Ok(collections) if collections.iter().any(|c| !c.locked) => ProviderState::Unlocked,
            Ok(collections) if collections.is_empty() => ProviderState::Unlocked,
            Ok(_) => ProviderState::Locked,
        }
    }

    fn list(&self) -> Result<Listing, ProviderError> {
        let mut listing = Listing::default();
        for collection in self.bus.collections()? {
            if checked_path(&collection.path).is_err() {
                continue;
            }
            if collection.locked {
                listing.locked.push(LockedPart {
                    reference: EntryRef::new(collection.path),
                    label: crate::cleantext::one_line_max(
                        &collection.label,
                        super::MAX_FIELD_CHARS,
                    ),
                });
                continue;
            }
            for item in self.bus.items(&collection.path)? {
                if own_item(&item) || checked_path(&item.path).is_err() {
                    continue;
                }
                if listing.entries.len() >= MAX_ENTRIES {
                    return Err(ProviderError::TooLarge("number of entries"));
                }
                listing.entries.push(ProviderEntry::shown(
                    EntryRef::new(item.path.clone()),
                    &item.label,
                    attribute(&item, USER_ATTRIBUTES),
                    attribute(&item, URL_ATTRIBUTES),
                    &collection.label,
                ));
            }
        }
        Ok(listing)
    }

    fn value(&self, entry: &EntryRef) -> Result<Secret, ProviderError> {
        let path = checked_path(entry.as_str())?;
        // Only items below a collection, never a collection itself.
        let Some((collection, _)) = path.rsplit_once('/') else {
            return Err(ProviderError::NotFound);
        };
        if collection.len() < COLLECTIONS.len() {
            return Err(ProviderError::NotFound);
        }
        // Only what the listing shows: an item of a collection the keyring lists, never one of
        // Patina's own (a plugin's token), whoever made up the reference.
        let known = self.bus.collections()?;
        match known.iter().find(|c| c.path == collection) {
            None => return Err(ProviderError::NotFound),
            Some(c) if c.locked => return Err(ProviderError::Locked),
            Some(_) => {}
        }
        let items = self.bus.items(collection)?;
        let item = items
            .iter()
            .find(|item| item.path == path)
            .ok_or(ProviderError::NotFound)?;
        if own_item(item) {
            return Err(ProviderError::NotFound);
        }
        self.bus.secret(path)
    }
}

/// A failure of the keyring as a provider error.
fn keyring_error(error: SecretError) -> ProviderError {
    match error {
        SecretError::Unavailable => {
            ProviderError::Unavailable("No system keyring (Secret Service) found.")
        }
        SecretError::Locked => ProviderError::Locked,
        SecretError::Failed(detail) => ProviderError::Failed(detail),
    }
}

fn service_error(error: secret_service::Error) -> ProviderError {
    match error {
        secret_service::Error::NoResult => ProviderError::NotFound,
        other => keyring_error(crate::keyring::store_error(other)),
    }
}

fn object_path(path: &str) -> Result<zbus::OwnedObjectPath, ProviderError> {
    zbus::OwnedObjectPath::try_from(path.to_owned()).map_err(|_| ProviderError::NotFound)
}

impl ServiceBus for crate::keyring::Keyring {
    fn collections(&self) -> Result<Vec<BusCollection>, ProviderError> {
        let service = self.connect().map_err(keyring_error)?;
        let mut out = Vec::new();
        for collection in service.get_all_collections().map_err(service_error)? {
            out.push(BusCollection {
                path: collection.collection_path.to_string(),
                label: collection.get_label().map_err(service_error)?,
                locked: collection.is_locked().map_err(service_error)?,
            });
        }
        Ok(out)
    }

    fn items(&self, collection: &str) -> Result<Vec<BusItem>, ProviderError> {
        let service = self.connect().map_err(keyring_error)?;
        let collection = service
            .get_collection_by_path(object_path(collection)?)
            .map_err(service_error)?;
        let mut out = Vec::new();
        for item in collection.get_all_items().map_err(service_error)? {
            if out.len() >= MAX_ENTRIES {
                return Err(ProviderError::TooLarge("number of entries"));
            }
            out.push(BusItem {
                path: item.item_path.to_string(),
                label: item.get_label().map_err(service_error)?,
                attributes: item.get_attributes().map_err(service_error)?,
            });
        }
        Ok(out)
    }

    fn secret(&self, item: &str) -> Result<Secret, ProviderError> {
        let service = self.connect().map_err(keyring_error)?;
        let item = service
            .get_item_by_path(object_path(item)?)
            .map_err(service_error)?;
        if item.is_locked().map_err(service_error)? {
            return Err(ProviderError::Locked);
        }
        item.get_secret().map(Secret::new).map_err(service_error)
    }

    fn unlock(&self, collection: &str) -> Result<(), ProviderError> {
        let service = self.connect().map_err(keyring_error)?;
        let collection = service
            .get_collection_by_path(object_path(collection)?)
            .map_err(service_error)?;
        collection.unlock().map_err(service_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
    const KPXC: &str = "/org/freedesktop/secrets/collection/ops_day";

    /// A keyring in memory: what was asked is recorded, unlocking only happens when asked.
    #[derive(Default)]
    struct FakeBus {
        collections: Mutex<Vec<BusCollection>>,
        items: HashMap<String, Vec<(BusItem, Vec<u8>)>>,
        unlocks: Mutex<Vec<String>>,
        secrets_read: Mutex<Vec<String>>,
        missing: bool,
    }

    fn item(path: &str, label: &str, attributes: &[(&str, &str)]) -> BusItem {
        BusItem {
            path: path.to_owned(),
            label: label.to_owned(),
            attributes: attributes
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    impl FakeBus {
        fn sample() -> FakeBus {
            let mut items = HashMap::new();
            items.insert(
                LOGIN.to_owned(),
                vec![
                    (
                        item(
                            &format!("{LOGIN}/1"),
                            "git credentials",
                            &[("user", "ops"), ("server", "git.example.com")],
                        ),
                        b"git-s3cret".to_vec(),
                    ),
                    (
                        item(
                            &format!("{LOGIN}/2"),
                            "Patina plugin token",
                            &[("xdg:schema", "io.github.chrweiss123.Patina.PluginToken")],
                        ),
                        b"tok3n".to_vec(),
                    ),
                ],
            );
            items.insert(
                KPXC.to_owned(),
                vec![(
                    item(
                        &format!("{KPXC}/aa11"),
                        "db01 root",
                        &[("UserName", "root"), ("URL", "ssh://db01.example.net")],
                    ),
                    b"kp-s3cret".to_vec(),
                )],
            );
            FakeBus {
                collections: Mutex::new(vec![
                    BusCollection {
                        path: LOGIN.into(),
                        label: "Login".into(),
                        locked: false,
                    },
                    BusCollection {
                        path: KPXC.into(),
                        label: "ops-day".into(),
                        locked: true,
                    },
                ]),
                items,
                ..FakeBus::default()
            }
        }

        fn locked(&self, path: &str) -> bool {
            self.collections
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.locked && path.starts_with(&c.path))
        }
    }

    impl ServiceBus for &FakeBus {
        fn collections(&self) -> Result<Vec<BusCollection>, ProviderError> {
            if self.missing {
                return Err(ProviderError::Unavailable(
                    "No system keyring (Secret Service) found.",
                ));
            }
            Ok(self.collections.lock().unwrap().clone())
        }

        fn items(&self, collection: &str) -> Result<Vec<BusItem>, ProviderError> {
            assert!(!self.locked(collection), "items of a locked collection");
            Ok(self
                .items
                .get(collection)
                .map(|items| items.iter().map(|(item, _)| item.clone()).collect())
                .unwrap_or_default())
        }

        fn secret(&self, path: &str) -> Result<Secret, ProviderError> {
            self.secrets_read.lock().unwrap().push(path.to_owned());
            if self.locked(path) {
                return Err(ProviderError::Locked);
            }
            self.items
                .values()
                .flatten()
                .find(|(item, _)| item.path == path)
                .map(|(_, secret)| Secret::new(secret.clone()))
                .ok_or(ProviderError::NotFound)
        }

        fn unlock(&self, collection: &str) -> Result<(), ProviderError> {
            self.unlocks.lock().unwrap().push(collection.to_owned());
            for c in self.collections.lock().unwrap().iter_mut() {
                if c.path == collection {
                    c.locked = false;
                }
            }
            Ok(())
        }
    }

    #[test]
    fn listing_shows_unlocked_items_names_locked_collections_and_never_reads_secrets() {
        let bus = FakeBus::sample();
        let provider = SecretServiceProvider::new(&bus);
        let listing = provider.list().unwrap();
        assert_eq!(
            listing.entries,
            [ProviderEntry::shown(
                EntryRef::new(format!("{LOGIN}/1")),
                "git credentials",
                "ops",
                "git.example.com",
                "Login"
            )]
        );
        assert_eq!(
            listing.locked,
            [LockedPart {
                reference: EntryRef::new(KPXC),
                label: "ops-day".into()
            }]
        );
        assert!(bus.secrets_read.lock().unwrap().is_empty());
        assert!(
            bus.unlocks.lock().unwrap().is_empty(),
            "never unlocks by itself"
        );
        assert_eq!(provider.state(), ProviderState::Unlocked);
    }

    #[test]
    fn a_value_is_read_only_when_asked_and_a_locked_one_is_never_unlocked() {
        let bus = FakeBus::sample();
        let provider = SecretServiceProvider::new(&bus);
        let secret = provider
            .value(&EntryRef::new(format!("{LOGIN}/1")))
            .unwrap();
        assert_eq!(secret.expose(), b"git-s3cret");
        assert_eq!(
            provider.value(&EntryRef::new(format!("{KPXC}/aa11"))).err(),
            Some(ProviderError::Locked)
        );
        assert!(bus.unlocks.lock().unwrap().is_empty());
        // On the user's request: unlocked, then listed and readable (KeePassXC's entry).
        provider.unlock(&EntryRef::new(KPXC)).unwrap();
        assert_eq!(*bus.unlocks.lock().unwrap(), [KPXC]);
        let listing = provider.list().unwrap();
        assert!(listing.locked.is_empty());
        let kp = &listing.entries[1];
        assert_eq!(
            (kp.name.as_str(), kp.user.as_str(), kp.url.as_str()),
            ("db01 root", "root", "ssh://db01.example.net")
        );
        assert_eq!(
            provider.value(&kp.reference).unwrap().expose(),
            b"kp-s3cret"
        );
    }

    #[test]
    fn references_outside_the_secret_service_are_refused_before_the_bus_is_asked() {
        let bus = FakeBus::sample();
        let provider = SecretServiceProvider::new(&bus);
        for bad in [
            "",
            "/",
            "/org/freedesktop/secrets/collection/",
            "/org/freedesktop/secrets/collection/login",
            "/org/freedesktop/secrets/session/1",
            "/org/freedesktop/secrets/collection/login/../x",
            "/org/freedesktop/secrets/collection/login//1",
            "/org/freedesktop/secrets/collection/login/1/",
            "/org/freedesktop/secrets/collection/login/1 2",
            "org/freedesktop/secrets/collection/login/1",
            "/org/freedesktop/secrets/collection/lo-gin/1",
        ] {
            assert_eq!(
                provider.value(&EntryRef::new(bad)).err(),
                Some(ProviderError::NotFound),
                "{bad:?}"
            );
        }
        assert!(bus.secrets_read.lock().unwrap().is_empty());
        // Unlocking takes only a collection the keyring listed.
        assert_eq!(
            provider
                .unlock(&EntryRef::new("/org/freedesktop/secrets/collection/other"))
                .err(),
            Some(ProviderError::NotFound)
        );
        assert_eq!(
            provider.unlock(&EntryRef::new("/org/freedesktop/x")).err(),
            Some(ProviderError::NotFound)
        );
        assert!(bus.unlocks.lock().unwrap().is_empty());
    }

    /// Attack: a made-up reference to Patina's own item (a plugin's token) or to an item
    /// outside the listed collections is refused; the bus never hands out its secret.
    #[test]
    fn a_made_up_reference_never_reads_patina_s_own_items() {
        let bus = FakeBus::sample();
        let provider = SecretServiceProvider::new(&bus);
        for bad in [
            format!("{LOGIN}/2"),
            format!("{LOGIN}/99"),
            "/org/freedesktop/secrets/collection/other/1".to_owned(),
        ] {
            assert_eq!(
                provider.value(&EntryRef::new(bad.clone())).err(),
                Some(ProviderError::NotFound),
                "{bad}"
            );
        }
        assert!(bus.secrets_read.lock().unwrap().is_empty());
        // A locked collection's item: refused at once, nothing listed or unlocked.
        assert_eq!(
            provider.value(&EntryRef::new(format!("{KPXC}/aa11"))).err(),
            Some(ProviderError::Locked)
        );
        assert!(bus.secrets_read.lock().unwrap().is_empty());
        assert!(bus.unlocks.lock().unwrap().is_empty());
    }

    #[test]
    fn no_keyring_is_missing() {
        let bus = FakeBus {
            missing: true,
            ..FakeBus::default()
        };
        let provider = SecretServiceProvider::new(&bus);
        assert_eq!(provider.state(), ProviderState::Missing);
        assert!(matches!(
            provider.list(),
            Err(ProviderError::Unavailable(_))
        ));
        let all_locked = FakeBus::sample();
        all_locked.collections.lock().unwrap()[0].locked = true;
        assert_eq!(
            SecretServiceProvider::new(&all_locked).state(),
            ProviderState::Locked
        );
    }

    /// The real adapter against a keyring daemon of the test's own (a private bus; skipped
    /// where gnome-keyring-daemon is missing): listing never unlocks, reading a locked item
    /// says so without a prompt.
    #[test]
    fn the_real_keyring_lists_and_reads_through_the_adapter() {
        use crate::keyring::Keyring;
        let Some(bus) = crate::keyring::tests::start(true) else {
            return;
        };
        let keyring = Keyring::at(&bus.address);
        {
            let service = keyring.connect().unwrap();
            let collection = service.get_default_collection().unwrap();
            collection
                .create_item(
                    "db01 root",
                    HashMap::from([("UserName", "root"), ("URL", "ssh://db01.example.net")]),
                    b"s3cret-db01",
                    true,
                    "text/plain",
                )
                .unwrap();
        }
        let provider = SecretServiceProvider::new(Keyring::at(&bus.address));
        let listing = provider.list().unwrap();
        let entry = listing
            .entries
            .iter()
            .find(|e| e.name == "db01 root")
            .expect("the item is listed");
        assert_eq!(entry.user, "root");
        assert_eq!(entry.url, "ssh://db01.example.net");
        assert_eq!(
            provider.value(&entry.reference).unwrap().expose(),
            b"s3cret-db01"
        );
        // Locked: named as locked, the value is refused without asking.
        let service = keyring.connect().unwrap();
        service.get_default_collection().unwrap().lock().unwrap();
        let listing = provider.list().unwrap();
        assert!(listing.entries.iter().all(|e| e.name != "db01 root"));
        assert!(!listing.locked.is_empty());
        assert_eq!(
            provider.value(&entry.reference).err(),
            Some(ProviderError::Locked)
        );
        assert!(service
            .get_default_collection()
            .unwrap()
            .is_locked()
            .unwrap());
    }
}
