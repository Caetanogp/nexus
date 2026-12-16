//! Windows, with the agent sandbox on (`crate::agent_sandbox`): the secrets in a sealed file, out of Credential
//! Manager. Any process of the person's can read a Credential Manager entry, a restricted one too. The file sits in a
//! folder that restricted processes cannot read, and its bytes are sealed for the person (DPAPI, `crate::dpapi`), so a
//! copy of the file is of no use elsewhere.
//!
//! - **The file is the newest.** Every write goes to the file and then removes the entry from the old store.
//! - **An old entry moves on its first read.** It is written to the file first, and removed from the old store only
//!   once that write succeeded.
//! - Turning the switch off again leaves the file in place, and the person signs in again.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::secrets::Vault;

/// Seals and opens the file's bytes.
pub trait Seal: Send + Sync {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String>;
    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String>;
}

/// The person's DPAPI key.
#[cfg(windows)]
pub struct Dpapi;

#[cfg(windows)]
impl Seal for Dpapi {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        crate::dpapi::protect(plain).map_err(|error| format!("Windows did not seal the sign-in: {error}"))
    }

    fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
        crate::dpapi::unprotect(sealed).map_err(|error| format!("Windows did not open the saved sign-in: {error}"))
    }
}

type Map = BTreeMap<String, String>;

/// Serializes the read-modify-write of the sealed file in this process.
static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub struct SealedVault {
    file: PathBuf,
    seal: Box<dyn Seal>,
    /// Where the secrets were before: Credential Manager, through the app's own keychain.
    old: Vault,
}

impl std::fmt::Debug for SealedVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealedVault")
            .field("file", &self.file)
            .finish_non_exhaustive()
    }
}

impl SealedVault {
    pub fn new(file: PathBuf, seal: Box<dyn Seal>, old: Vault) -> Self {
        Self { file, seal, old }
    }

    /// The entries: none when the file is not there, an `Err` for anything else, so an unreadable file never reads as
    /// an empty one that the next write replaces.
    fn read(&self) -> Result<Map, String> {
        let fail = |error: String| {
            format!(
                "Nexus could not read its saved sign-ins ({}): {error}",
                self.file.display()
            )
        };
        let sealed = match std::fs::read(&self.file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
            Err(error) => return Err(fail(error.to_string())),
        };
        let plain = self.seal.open(&sealed).map_err(fail)?;
        serde_json::from_slice(&plain).map_err(|error| fail(error.to_string()))
    }

    fn edit(&self, change: impl FnOnce(&mut Map)) -> Result<(), String> {
        let _guard = LOCK.lock().map_err(|_| "sealed vault poisoned".to_string())?;
        let fail = |error: String| format!("Nexus could not save the sign-in: {error}");
        let mut map = self.read()?;
        change(&mut map);
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|error| fail(error.to_string()))?;
        }
        let plain = serde_json::to_vec(&map).map_err(|error| fail(error.to_string()))?;
        let sealed = self.seal.seal(&plain).map_err(fail)?;
        crate::atomic_file::write_atomic_private(&self.file, &sealed).map_err(|error| fail(error.to_string()))
    }

    /// Remove `account` from the old store. A failure is logged: the file has the secret, and it wins.
    fn drop_old(&self, account: &str) {
        if let Err(error) = self.old.delete(account) {
            eprintln!("nexus-desktop: sealed vault: the old entry was not removed: {error}");
        }
    }

    pub fn try_get(&self, account: &str) -> Result<Option<String>, String> {
        if let Some(secret) = self.read()?.remove(account) {
            return Ok(Some(secret));
        }
        let Some(secret) = self.old.try_get(account)? else {
            return Ok(None);
        };
        let moved = self.edit(|map| {
            map.insert(account.to_string(), secret.clone());
        });
        match moved {
            Ok(()) => self.drop_old(account),
            Err(error) => eprintln!("nexus-desktop: sealed vault: the entry stays where it was for now: {error}"),
        }
        Ok(Some(secret))
    }

    pub fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.edit(|map| {
            map.insert(account.to_string(), secret.to_string());
        })?;
        self.drop_old(account);
        Ok(())
    }

    /// Delete the account in both places, so a sign-out never leaves a copy that the next read moves back.
    pub fn delete(&self, account: &str) -> Result<(), String> {
        self.old.delete(account)?;
        if self.read()?.contains_key(account) {
            self.edit(|map| {
                map.remove(account);
            })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// Reverses the bytes: enough to prove the file is not written in the clear.
    struct Mirror;

    impl Seal for Mirror {
        fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            Ok(plain.iter().rev().copied().collect())
        }

        fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, String> {
            Ok(sealed.iter().rev().copied().collect())
        }
    }

    fn vault(name: &str) -> (SealedVault, Vault, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nexus-sealed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let old = Vault::Memory(Arc::default());
        (
            SealedVault::new(dir.join("vault.bin"), Box::new(Mirror), old.clone()),
            old,
            dir,
        )
    }

    #[test]
    fn an_old_entry_moves_into_the_sealed_file_on_its_first_read() {
        let (sealed, old, dir) = vault("move");
        old.set("https://gw", "token-a").expect("old write");
        assert_eq!(sealed.try_get("https://gw").expect("read"), Some("token-a".into()));
        assert_eq!(old.get("https://gw"), None, "the old store no longer has it");
        let bytes = std::fs::read(dir.join("vault.bin")).expect("the file");
        assert!(
            !String::from_utf8_lossy(&bytes).contains("token-a"),
            "sealed, not in the clear"
        );
        assert_eq!(sealed.try_get("https://gw").expect("read"), Some("token-a".into()));
        assert_eq!(sealed.try_get("https://other").expect("read"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writes_go_to_the_file_and_deletes_reach_both() {
        let (sealed, old, dir) = vault("write");
        old.set("a", "stale").expect("old write");
        sealed.set("a", "fresh").expect("write");
        assert_eq!(old.get("a"), None);
        assert_eq!(sealed.try_get("a").expect("read"), Some("fresh".into()));
        old.set("a", "older copy").expect("old write");
        sealed.delete("a").expect("delete");
        assert_eq!(old.get("a"), None);
        assert_eq!(sealed.try_get("a").expect("read"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_file_is_an_error_not_an_empty_vault() {
        let (sealed, _old, dir) = vault("broken");
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join("vault.bin"), b"not json").expect("write");
        assert!(sealed.try_get("a").is_err());
        assert!(
            sealed.set("a", "b").is_err(),
            "a write never replaces what it could not read"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
