//! Desktop-owned identity and process protection for local ACP.

use std::path::Path;
use uuid::Uuid;

pub fn person_id(id: &str) -> Uuid {
    use sha2::{Digest, Sha256};
    let hash = Sha256::new()
        .chain_update(b"nexus-desktop-local-acp-person\0")
        .chain_update(id)
        .finalize();
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash[..16]);
    Uuid::from_bytes(bytes)
}

pub fn installation(dir: &Path) -> Result<Uuid, String> {
    use std::io::Write as _;
    const ERROR: &str = "The local ACP installation identity is unavailable.";
    let path = dir.join("installation");
    match std::fs::read_to_string(&path) {
        Ok(value) => {
            return Uuid::parse_str(&value)
                .ok()
                .filter(|id| !id.is_nil())
                .ok_or(ERROR.into());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(ERROR.into()),
    }
    nexus_client::config::create_private_dir(dir).map_err(|_| ERROR)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| ERROR)?;
    let id = Uuid::new_v4();
    write!(file, "{id}").map_err(|_| ERROR)?;
    file.as_file().sync_all().map_err(|_| ERROR)?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(id),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => installation(dir),
        Err(_) => Err(ERROR.into()),
    }
}

pub fn allowed_policy() -> bool {
    let (policy, path) = nexus_desktop_core::settings::managed();
    let default = nexus_client::config::managed_config_path(&|_| None);
    policy.allow_local_cache
        && policy.errors.is_empty()
        && policy.forced.is_empty()
        && policy.managed.is_none()
        && policy.organization.is_none()
        && path == default
        && std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}
