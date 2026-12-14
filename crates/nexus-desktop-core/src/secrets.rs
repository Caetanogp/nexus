//! The credential, in the OS's credential store only (`keyring`): Keychain on macOS, Credential Manager on Windows,
//! the Secret Service on Linux. One entry per Gateway (service `xyz.nexus.desktop`, account the Gateway URL), so
//! pointing the app at another Gateway never sends it this one's token. Never written to disk by the app, never sent
//! to the webview. `NEXUS_DESKTOP_KEYCHAIN_SERVICE` names another service (development: a throwaway entry that a
//! rebuilt, ad-hoc signed app can read without a Keychain prompt, deleted afterwards).

use keyring::{Entry, Error};

pub const SERVICE: &str = "xyz.nexus.desktop";

/// The own service and the old one to copy from: on macOS, an older Nexus install's service (or `named`) with
/// `-gpui` added, copying from it; elsewhere that service itself, with nothing to copy.
pub fn keychain_services(named: Option<&str>, macos: bool) -> (String, Option<String>) {
    let old = named.filter(|named| !named.is_empty()).unwrap_or(SERVICE);
    if macos {
        (format!("{old}-gpui"), Some(old.to_string()))
    } else {
        (old.to_string(), None)
    }
}

/// The service the entries are kept under: `NEXUS_DESKTOP_KEYCHAIN_SERVICE`, else [`SERVICE`].
fn service() -> String {
    std::env::var("NEXUS_DESKTOP_KEYCHAIN_SERVICE")
        .ok()
        .filter(|service| !service.is_empty())
        .unwrap_or_else(|| SERVICE.to_string())
}

/// Where tokens live: the OS store, or memory (tests, and `NEXUS_DESKTOP_KEYCHAIN=memory` for measurements that must
/// not touch the person's keychain).
#[derive(Debug, Clone)]
pub enum Vault {
    Os,
    /// Nexus GPUI's keychain: its own items, each read once per launch and held (src/own_keychain.rs).
    Own(std::sync::Arc<crate::own_keychain::OwnKeychain>),
    /// A JSON file in the config folder, readable by its owner only. Never asks the person for anything: the Linux
    /// Secret Service asks for a password when its keyring is locked or missing, and a fresh install often has neither.
    File(std::path::PathBuf),
    /// Linux with [`LINUX_KEYRING_FLAG`] on: the Secret Service, with the file for what it cannot keep ([`Keyring`]).
    Keyring(std::sync::Arc<Keyring>),
    /// Windows with the agent sandbox on: a sealed file that restricted processes cannot read
    /// (`crate::sealed_vault`).
    Sealed(std::sync::Arc<crate::sealed_vault::SealedVault>),
    Memory(std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>),
}

impl Vault {
    pub fn from_env() -> Vault {
        if std::env::var("NEXUS_DESKTOP_KEYCHAIN").as_deref() == Ok("memory") {
            Vault::Memory(Default::default())
        } else {
            Vault::Os
        }
    }

    /// The store a shell without an older Nexus install's items uses: the OS store on macOS and Windows, where the
    /// person is asked nothing for an app signed with a stable identity, and the file on Linux, or the Secret Service
    /// with [`LINUX_KEYRING_FLAG`] on. `NEXUS_DESKTOP_KEYCHAIN` overrides: `memory`, `os` or `file`.
    pub fn native() -> Vault {
        let file = || {
            crate::settings::config_dir()
                .map(|dir| Vault::File(dir.join("vault.json")))
                .unwrap_or_else(|| Vault::Memory(Default::default()))
        };
        match std::env::var("NEXUS_DESKTOP_KEYCHAIN").as_deref() {
            Ok("memory") => Vault::Memory(Default::default()),
            Ok("os") => Vault::Os,
            Ok("file") => file(),
            _ if cfg!(target_os = "linux") => match file() {
                Vault::File(path) if linux_keyring_on() => Vault::Keyring(std::sync::Arc::new(Keyring::new(
                    Box::new(crate::own_keychain::OsStore),
                    &service(),
                    path,
                ))),
                other => other,
            },
            _ => Vault::Os,
        }
    }

    pub fn get(&self, gateway: &str) -> Option<String> {
        self.try_get(gateway).ok().flatten()
    }

    /// Like [`Vault::get`], but a store that fails to answer is an `Err`, not "no entry". For callers that would
    /// make a new secret on `None`, and so orphan the one that is there.
    pub fn try_get(&self, gateway: &str) -> Result<Option<String>, String> {
        match self {
            Vault::File(path) => Ok(read_file(path)?.remove(gateway)),
            Vault::Keyring(keyring) => keyring.try_get(gateway),
            Vault::Sealed(sealed) => sealed.try_get(gateway),
            Vault::Os => match Entry::new(&service(), gateway).and_then(|entry| entry.get_password()) {
                Ok(token) => Ok(Some(token)),
                Err(Error::NoEntry) => Ok(None),
                Err(error) => Err(format!("The keychain did not answer: {error}")),
            },
            Vault::Own(own) => own.read(gateway).map_err(|unread| unread.to_string()),
            Vault::Memory(map) => Ok(map
                .lock()
                .map_err(|_| "memory vault poisoned".to_string())?
                .get(gateway)
                .cloned()),
        }
    }

    /// Like [`Vault::get`], but on macOS never from an older Nexus install's items, so it never shows a keychain
    /// dialog. For a secret this app can make again at no cost, such as the notification device token.
    pub fn get_own(&self, account: &str) -> Option<String> {
        match self {
            Vault::Own(own) => own.peek(account),
            other => other.get(account),
        }
    }

    pub fn set(&self, gateway: &str, token: &str) -> Result<(), String> {
        match self {
            Vault::File(path) => edit_file(path, |map| {
                map.insert(gateway.to_string(), token.to_string());
            }),
            Vault::Keyring(keyring) => keyring.set(gateway, token),
            Vault::Sealed(sealed) => sealed.set(gateway, token),
            Vault::Os => Entry::new(&service(), gateway)
                .and_then(|entry| entry.set_password(token))
                .map_err(|error| format!("The keychain did not save the sign-in: {error}")),
            Vault::Own(own) => own
                .write(gateway, token)
                .map_err(|error| format!("The keychain did not save the sign-in: {error}")),
            Vault::Memory(map) => {
                map.lock()
                    .map_err(|_| "memory vault poisoned".to_string())?
                    .insert(gateway.to_string(), token.to_string());
                Ok(())
            }
        }
    }

    /// Delete the entry; one that is not there is fine.
    pub fn delete(&self, gateway: &str) -> Result<(), String> {
        match self {
            Vault::File(path) => edit_file(path, |map| {
                map.remove(gateway);
            }),
            Vault::Keyring(keyring) => keyring.delete(gateway),
            Vault::Sealed(sealed) => sealed.delete(gateway),
            Vault::Os => match Entry::new(&service(), gateway).and_then(|entry| entry.delete_credential()) {
                Ok(()) | Err(Error::NoEntry) => Ok(()),
                Err(error) => Err(format!("The keychain did not delete the sign-in: {error}")),
            },
            Vault::Own(own) => own
                .delete(gateway)
                .map_err(|error| format!("The keychain did not delete the sign-in: {error}")),
            Vault::Memory(map) => {
                map.lock()
                    .map_err(|_| "memory vault poisoned".to_string())?
                    .remove(gateway);
                Ok(())
            }
        }
    }

    /// `gateway`'s token. When it has none and `retired` has one, the token moves to `gateway` (the same Gateway
    /// under a new host), so the person stays signed in. A failed write keeps the token where it is and returns it
    /// anyway: the next start tries the move again.
    pub fn get_or_adopt(&self, gateway: &str, retired: &str) -> Option<String> {
        if let Some(token) = self.get(gateway) {
            return Some(token);
        }
        let token = self.get(retired)?;
        if self.set(gateway, &token).is_ok() {
            // A leftover entry is harmless: `gateway` has the token now, and it wins on every later call.
            let _ = self.delete(retired);
        }
        Some(token)
    }
}

/// The switch that keeps the desktop sign-in in the Secret Service on Linux, in place of the plaintext `vault.json`:
/// `on`, `1` or `true`. Off, which is the default, everything stays in the file as before. `NEXUS_DESKTOP_KEYCHAIN`
/// still wins when it is set.
pub const LINUX_KEYRING_FLAG: &str = "NEXUS_DESKTOP_LINUX_KEYRING";

/// Whether [`LINUX_KEYRING_FLAG`] is on in this process.
pub fn linux_keyring_on() -> bool {
    flag_on(std::env::var(LINUX_KEYRING_FLAG).ok().as_deref())
}

fn flag_on(value: Option<&str>) -> bool {
    value.is_some_and(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "1" | "true"))
}

/// The Linux secrets in the Secret Service, moved there from `vault.json`.
///
/// - **A file entry is the newest.** Every write that reaches the Secret Service removes the account's file entry, so
///   an entry still in the file was written when the Secret Service could not take it. A read moves it: it writes the
///   Secret Service first, and removes the file entry only once that write succeeded.
/// - **No Secret Service, the file.** On a computer without one (headless, no session bus), or one that fails to
///   answer, this run keeps every secret in the file, as before, and says so once in the log.
/// - **A locked keyring asks.** A locked keyring shows its own unlock dialog (GNOME Keyring, KWallet), as for any
///   Linux app. When the person leaves it locked, the read or the save fails: nothing new goes to the file, and the
///   next read or save asks again. An entry already in the file stays there until the keyring takes it.
pub struct Keyring {
    store: Box<dyn crate::own_keychain::Store>,
    service: String,
    file: std::path::PathBuf,
    /// Set once the Secret Service failed: from then on this run uses the file only.
    unreachable: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for Keyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyring")
            .field("service", &self.service)
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl Keyring {
    pub fn new(store: Box<dyn crate::own_keychain::Store>, service: &str, file: std::path::PathBuf) -> Self {
        Self {
            store,
            service: service.to_string(),
            file,
            unreachable: Default::default(),
        }
    }

    fn reachable(&self) -> bool {
        !self.unreachable.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// From now on this run keeps secrets in the file. Logged once.
    fn fall_back(&self, error: &str) {
        if !self.unreachable.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!(
                "nexus-desktop: keyring: the Secret Service did not answer ({error}), so secrets stay in {} for this run",
                self.file.display()
            );
        }
    }

    /// Remove the account's file entry, when there is one: the Secret Service has it now.
    fn drop_file_copy(&self, account: &str) {
        if read_file(&self.file).is_ok_and(|map| map.contains_key(account)) {
            let _ = edit_file(&self.file, |map| {
                map.remove(account);
            });
        }
    }

    fn try_get(&self, account: &str) -> Result<Option<String>, String> {
        let from_file = read_file(&self.file).map(|mut map| map.remove(account));
        if !self.reachable() {
            return from_file;
        }
        if let Ok(Some(secret)) = &from_file {
            match self.store.write_kept(&self.service, account, secret) {
                Ok(()) => self.drop_file_copy(account),
                // Left locked: the entry stays in the file, and the next read asks again.
                Err(error) if locked(&error) => {}
                Err(error) => self.fall_back(&error.to_string()),
            }
            return from_file;
        }
        match self.store.read(&self.service, account) {
            Ok(Some(secret)) => Ok(Some(secret)),
            Ok(None) => from_file,
            Err(error) if locked(&error) => Err(format!(
                "The keyring stayed locked, so Nexus could not read the sign-in: {error}"
            )),
            Err(error) => {
                self.fall_back(&error.to_string());
                from_file
            }
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        if self.reachable() {
            match self.store.write_kept(&self.service, account, secret) {
                Ok(()) => {
                    self.drop_file_copy(account);
                    return Ok(());
                }
                Err(error) if locked(&error) => {
                    return Err(format!(
                        "The keyring stayed locked, so Nexus did not save the sign-in: {error}"
                    ));
                }
                Err(error) => self.fall_back(&error.to_string()),
            }
        }
        edit_file(&self.file, |map| {
            map.insert(account.to_string(), secret.to_string());
        })
    }

    /// Delete the account in both places, so a sign-out never leaves a copy that the next start reads back.
    fn delete(&self, account: &str) -> Result<(), String> {
        if self.reachable() {
            self.store
                .delete(&self.service, account)
                .map_err(|error| format!("The keychain did not delete the sign-in: {error}"))?;
        }
        if read_file(&self.file).is_ok_and(|map| !map.contains_key(account)) {
            return Ok(());
        }
        edit_file(&self.file, |map| {
            map.remove(account);
        })
    }
}

/// Whether the Secret Service answered but stayed locked: the person dismissed its unlock dialog. That is not a
/// missing Secret Service, so it never moves the run to the file.
fn locked(error: &keyring::Error) -> bool {
    matches!(error, keyring::Error::NoStorageAccess(_))
}

type FileMap = std::collections::BTreeMap<String, String>;

/// Serializes the read-modify-write of every file vault in this process.
static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The file's entries: none when the file is not there, an `Err` for anything else (unreadable, not valid JSON), so a
/// hand edit or a permission problem never reads as an empty vault that the next write then replaces.
fn read_file(path: &std::path::Path) -> Result<FileMap, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("Nexus could not read its saved sign-ins ({}): {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(FileMap::new()),
        Err(error) => Err(format!(
            "Nexus could not read its saved sign-ins ({}): {error}",
            path.display()
        )),
    }
}

/// Apply `change` and write the file back: owner-only from the first byte, replaced whole so a crash never leaves half.
fn edit_file(path: &std::path::Path, change: impl FnOnce(&mut FileMap)) -> Result<(), String> {
    let _guard = FILE_LOCK.lock().map_err(|_| "file vault poisoned".to_string())?;
    let fail = |error: std::io::Error| format!("Nexus could not save the sign-in: {error}");
    let mut map = read_file(path)?;
    change(&mut map);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let text = serde_json::to_string(&map).map_err(|error| error.to_string())?;
    crate::atomic_file::write_atomic_private(path, text.as_bytes()).map_err(fail)
}

/// A fingerprint of a token for the webview (its query cache's scope): tells two credentials apart, reveals nothing
/// usable. Never the token.
pub fn marker(token: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    "nexus-desktop".hash(&mut hasher);
    token.hash(&mut hasher);
    format!("desktop:{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_vault_and_markers() {
        let vault = Vault::Memory(Default::default());
        assert_eq!(vault.get("http://g"), None);
        vault.set("http://g", "nxc_1").expect("set");
        assert_eq!(vault.get("http://g").as_deref(), Some("nxc_1"));
        vault.delete("http://g").expect("delete");
        vault.delete("http://g").expect("delete again");
        assert_eq!(vault.get("http://g"), None);
        assert_eq!(marker("nxc_1"), marker("nxc_1"));
        assert_ne!(marker("nxc_1"), marker("nxc_2"));
        assert!(!marker("nxc_1").contains("nxc_1"));
    }

    #[test]
    fn a_sign_in_on_the_retired_host_moves_to_the_new_one() {
        let vault = Vault::Memory(Default::default());
        let retired = "https://api.nexus.xyz";
        vault.set(retired, "nxc_old").expect("set");
        assert_eq!(
            vault.get_or_adopt("https://api.nexus.inc", retired).as_deref(),
            Some("nxc_old")
        );
        assert_eq!(vault.get("https://api.nexus.inc").as_deref(), Some("nxc_old"));
        assert_eq!(vault.get(retired), None);
        vault.set(retired, "nxc_stale").expect("set");
        assert_eq!(
            vault.get_or_adopt("https://api.nexus.inc", retired).as_deref(),
            Some("nxc_old"),
            "a token already on the new host wins"
        );
        assert_eq!(
            vault.get(retired).as_deref(),
            Some("nxc_stale"),
            "the stale retired entry stays; the new host wins on every call"
        );
        assert_eq!(vault.get_or_adopt("https://other.test", "https://none.test"), None);
    }

    #[test]
    fn file_vault_round_trips_and_is_owner_only() {
        let dir = std::env::temp_dir().join(format!("nexus-vault-test-{}", std::process::id()));
        let path = dir.join("vault.json");
        let vault = Vault::File(path.clone());
        assert_eq!(vault.get("a"), None);
        vault.set("a", "one").expect("set");
        vault.set("b", "two").expect("set");
        assert_eq!(vault.get("a").as_deref(), Some("one"));
        vault.delete("a").expect("delete");
        vault.delete("a").expect("delete again");
        assert_eq!(vault.get("a"), None);
        assert_eq!(vault.get("b").as_deref(), Some("two"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(dir).ok();
    }

    /// The OS store itself (Keychain, Credential Manager, Secret Service): writes, reads and deletes one entry under a
    /// test account. Ignored by default (CI has no keychain); run with `cargo test -- --ignored keychain`.
    #[test]
    #[ignore]
    fn keychain_round_trip() {
        let vault = Vault::Os;
        let account = format!("nexus-desktop-test-{}", std::process::id());
        vault.set(&account, "nxc_test_token").expect("set");
        assert_eq!(vault.get(&account).as_deref(), Some("nxc_test_token"));
        vault.delete(&account).expect("delete");
        assert_eq!(vault.get(&account), None);
    }

    /// A Secret Service stand-in: its entries, and whether it answers at all.
    #[derive(Default)]
    struct FakeService {
        entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
        down: std::sync::atomic::AtomicBool,
        /// Answers, but the person leaves its unlock dialog dismissed.
        locked: std::sync::atomic::AtomicBool,
        writes: std::sync::atomic::AtomicUsize,
    }

    impl FakeService {
        fn set_down(&self, down: bool) {
            self.down.store(down, std::sync::atomic::Ordering::Relaxed);
        }

        fn down(&self) -> bool {
            self.down.load(std::sync::atomic::Ordering::Relaxed)
        }

        fn set_locked(&self, locked: bool) {
            self.locked.store(locked, std::sync::atomic::Ordering::Relaxed);
        }

        fn locked(&self) -> Option<keyring::Error> {
            self.locked
                .load(std::sync::atomic::Ordering::Relaxed)
                .then(|| keyring::Error::NoStorageAccess("prompt dismissed".into()))
        }

        fn entry(&self, account: &str) -> Option<String> {
            self.entries.lock().expect("entries").get(account).cloned()
        }
    }

    struct Shared(std::sync::Arc<FakeService>);

    impl crate::own_keychain::Store for Shared {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, keyring::Error> {
            assert_eq!(service, "svc");
            if self.0.down() {
                return Err(keyring::Error::NoDefaultStore);
            }
            if let Some(locked) = self.0.locked() {
                return Err(locked);
            }
            Ok(self.0.entry(account))
        }

        fn write_kept(&self, service: &str, account: &str, secret: &str) -> Result<(), keyring::Error> {
            if let Some(locked) = self.0.locked() {
                return Err(locked);
            }
            self.write(service, account, secret)
                .map_err(|error| keyring::Error::PlatformFailure(error.into()))
        }

        fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
            assert_eq!(service, "svc");
            if self.0.down() {
                return Err("no session bus".into());
            }
            self.0.writes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.0
                .entries
                .lock()
                .expect("entries")
                .insert(account.to_string(), secret.to_string());
            Ok(())
        }

        fn delete(&self, service: &str, account: &str) -> Result<(), String> {
            assert_eq!(service, "svc");
            if self.0.down() {
                return Err("no session bus".into());
            }
            self.0.entries.lock().expect("entries").remove(account);
            Ok(())
        }
    }

    /// A fresh `vault.json` path for one test.
    fn vault_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("nexus-keyring-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("vault.json")
    }

    /// One run's keyring vault over `path`.
    fn keyring_at(path: &std::path::Path, service: &std::sync::Arc<FakeService>) -> Vault {
        Vault::Keyring(std::sync::Arc::new(Keyring::new(
            Box::new(Shared(service.clone())),
            "svc",
            path.to_path_buf(),
        )))
    }

    fn in_file(path: &std::path::Path, account: &str) -> Option<String> {
        read_file(path).expect("file").remove(account)
    }

    #[test]
    fn the_linux_keyring_switch_is_off_unless_turned_on() {
        for value in [None, Some(""), Some("0"), Some("off"), Some("yes")] {
            assert!(!flag_on(value), "{value:?}");
        }
        for value in ["on", "1", "true", " TRUE "] {
            assert!(flag_on(Some(value)), "{value}");
        }
    }

    #[test]
    fn a_plaintext_sign_in_moves_to_the_keyring_on_first_read() {
        let service = std::sync::Arc::new(FakeService::default());
        let path = vault_path("moves");
        Vault::File(path.clone()).set("https://g", "nxc_old").expect("seed");
        Vault::File(path.clone()).set("cloud-github", "gho_1").expect("seed");
        let vault = keyring_at(&path, &service);

        assert_eq!(vault.get("https://g").as_deref(), Some("nxc_old"));
        assert_eq!(service.entry("https://g").as_deref(), Some("nxc_old"));
        assert_eq!(in_file(&path, "https://g"), None, "removed once the keyring has it");
        assert_eq!(
            in_file(&path, "cloud-github").as_deref(),
            Some("gho_1"),
            "another account moves on its own first read"
        );
        assert_eq!(
            vault.get("https://g").as_deref(),
            Some("nxc_old"),
            "then read from the keyring"
        );

        vault.set("https://g", "nxc_new").expect("set");
        assert_eq!(service.entry("https://g").as_deref(), Some("nxc_new"));
        assert_eq!(in_file(&path, "https://g"), None);

        vault.delete("https://g").expect("delete");
        assert_eq!(service.entry("https://g"), None);
        assert_eq!(vault.get("https://g"), None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_failed_keyring_write_keeps_the_plaintext_entry() {
        let service = std::sync::Arc::new(FakeService::default());
        let path = vault_path("failed-write");
        Vault::File(path.clone()).set("https://g", "nxc_old").expect("seed");
        service.set_down(true);

        assert_eq!(keyring_at(&path, &service).get("https://g").as_deref(), Some("nxc_old"));
        assert_eq!(
            in_file(&path, "https://g").as_deref(),
            Some("nxc_old"),
            "never removed without a keyring copy"
        );
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn without_a_secret_service_the_file_is_used_as_before() {
        let service = std::sync::Arc::new(FakeService::default());
        service.set_down(true);
        let path = vault_path("headless");
        let vault = keyring_at(&path, &service);

        assert_eq!(vault.get("https://g"), None);
        vault.set("https://g", "nxc_1").expect("set");
        assert_eq!(vault.get("https://g").as_deref(), Some("nxc_1"));
        assert_eq!(in_file(&path, "https://g").as_deref(), Some("nxc_1"));
        vault.delete("https://g").expect("delete");
        assert_eq!(vault.get("https://g"), None);

        // The Secret Service coming back mid-run changes nothing: this run stays on the file.
        service.set_down(false);
        vault.set("https://g", "nxc_2").expect("set");
        assert_eq!(service.writes.load(std::sync::atomic::Ordering::Relaxed), 0);
        assert_eq!(in_file(&path, "https://g").as_deref(), Some("nxc_2"));

        // The next run moves what this one kept in the file.
        assert_eq!(keyring_at(&path, &service).get("https://g").as_deref(), Some("nxc_2"));
        assert_eq!(service.entry("https://g").as_deref(), Some("nxc_2"));
        assert_eq!(in_file(&path, "https://g"), None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    /// A locked keyring the person does not unlock: the read and the save fail, nothing new goes to the file, and the
    /// run does not give up on the keyring. Once unlocked, it is used, and a file entry moves there.
    #[test]
    fn a_locked_keyring_is_asked_again_and_never_replaced_by_the_file() {
        let service = std::sync::Arc::new(FakeService::default());
        let path = vault_path("locked");
        Vault::File(path.clone()).set("cloud-github", "gho_1").expect("seed");
        service
            .entries
            .lock()
            .expect("entries")
            .insert("https://g".into(), "nxc_kept".into());
        service.set_locked(true);
        let vault = keyring_at(&path, &service);

        assert!(
            vault.try_get("https://g").is_err(),
            "a locked read is not a missing sign-in"
        );
        assert!(vault.set("https://g", "nxc_new").is_err(), "a locked save fails");
        assert_eq!(in_file(&path, "https://g"), None, "never saved in the file");
        assert_eq!(
            vault.get("cloud-github").as_deref(),
            Some("gho_1"),
            "an entry already in the file still reads"
        );
        assert_eq!(
            in_file(&path, "cloud-github").as_deref(),
            Some("gho_1"),
            "and stays there while locked"
        );

        service.set_locked(false);
        assert_eq!(
            vault.get("https://g").as_deref(),
            Some("nxc_kept"),
            "asked again once unlocked"
        );
        vault.set("https://g", "nxc_new").expect("set");
        assert_eq!(service.entry("https://g").as_deref(), Some("nxc_new"));
        assert_eq!(vault.get("cloud-github").as_deref(), Some("gho_1"));
        assert_eq!(service.entry("cloud-github").as_deref(), Some("gho_1"));
        assert_eq!(in_file(&path, "cloud-github"), None, "moved once the keyring took it");
        assert_eq!(in_file(&path, "https://g"), None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    /// [`Keyring`] over the real OS store (on Linux, the Secret Service): a plaintext entry moves there and leaves the
    /// file. Ignored by default (CI has no keychain); run with `cargo test -- --ignored keychain`.
    #[test]
    #[ignore]
    fn keychain_takes_a_plaintext_entry() {
        let path = vault_path("os");
        let account = format!("nexus-desktop-test-{}", std::process::id());
        Vault::File(path.clone()).set(&account, "nxc_test_token").expect("seed");
        let vault = Vault::Keyring(std::sync::Arc::new(Keyring::new(
            Box::new(crate::own_keychain::OsStore),
            "xyz.nexus.desktop-test",
            path.clone(),
        )));
        assert_eq!(vault.get(&account).as_deref(), Some("nxc_test_token"));
        assert_eq!(in_file(&path, &account), None, "the Secret Service took it");
        assert_eq!(vault.get(&account).as_deref(), Some("nxc_test_token"));
        vault.delete(&account).expect("delete");
        assert_eq!(vault.get(&account), None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_file_entry_left_by_a_run_without_the_keyring_wins() {
        let service = std::sync::Arc::new(FakeService::default());
        let path = vault_path("newest");
        let vault = keyring_at(&path, &service);
        vault.set("https://g", "nxc_keyring").expect("set");
        // A run that had no Secret Service signed in again and wrote the file.
        Vault::File(path.clone()).set("https://g", "nxc_newer").expect("file");

        assert_eq!(vault.get("https://g").as_deref(), Some("nxc_newer"));
        assert_eq!(service.entry("https://g").as_deref(), Some("nxc_newer"));
        assert_eq!(in_file(&path, "https://g"), None);
        let _ = std::fs::remove_dir_all(path.parent().expect("dir"));
    }

    #[test]
    fn a_file_vault_that_cannot_be_read_is_left_alone() {
        let dir = std::env::temp_dir().join(format!("nexus-vault-unreadable-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("vault.json");
        let vault = Vault::File(path.clone());
        assert_eq!(vault.try_get("g"), Ok(None));
        vault.set("g", "nxc_1").expect("set");
        assert_eq!(vault.try_get("g"), Ok(Some("nxc_1".to_string())));

        std::fs::write(&path, "{ not json").expect("write");
        assert!(vault.try_get("g").is_err());
        assert_eq!(vault.get("g"), None);
        assert!(vault.set("h", "nxc_2").is_err());
        assert!(vault.delete("g").is_err());
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "{ not json");

        // A leftover temp file with loose permissions does not leak into the new vault.
        std::fs::write(&path, "{}").expect("reset");
        std::fs::write(path.with_extension("tmp"), "old").expect("tmp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path.with_extension("tmp"), std::fs::Permissions::from_mode(0o644))
                .expect("chmod");
        }
        vault.set("g", "nxc_3").expect("set");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
