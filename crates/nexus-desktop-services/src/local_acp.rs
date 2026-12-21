//! Desktop-owned identity and process protection for local ACP.

use std::path::Path;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use std::path::PathBuf;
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

const IDENTITY_ERROR: &str = "The local ACP installation identity is unavailable.";

const DATABASE_ERROR: &str = "The local ACP profile database is unavailable.";

#[cfg(target_os = "macos")]
mod acl;
#[cfg(target_os = "macos")]
pub(crate) fn install_registry_acl_check() {
    acl::install();
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod storage;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use storage::{current_installation, existing_profile_database, installation, profile_database};

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn installation(_data: &Path) -> Result<Uuid, String> {
    Err(IDENTITY_ERROR.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn current_installation(_data: &Path) -> Result<Uuid, String> {
    Err(IDENTITY_ERROR.into())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn profile_database() -> Result<PathBuf, &'static str> {
    Err(DATABASE_ERROR)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn existing_profile_database() -> Result<PathBuf, &'static str> {
    Err(DATABASE_ERROR)
}

pub fn allowed_policy() -> bool {
    // Storage is ready on macOS before Desktop enables custom ACP for accounts.
    if cfg!(target_os = "macos") && !nexus_workbench::local_acp::launch_configured() {
        return false;
    }
    let (policy, path) = nexus_desktop_core::settings::managed();
    let default = nexus_client::config::managed_config_path(&|_| None);
    allows_unmanaged_launch(&policy, &path, &default)
}

pub(super) fn allows_unmanaged_launch(
    policy: &nexus_desktop_core::policy::Policy,
    path: &Path,
    default: &Path,
) -> bool {
    policy.allow_local_cache
        && policy.errors.is_empty()
        && policy.forced.is_empty()
        && policy.managed.is_none()
        && policy.organization.is_none()
        && path == default
        && std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

#[cfg(target_os = "linux")]
pub(super) fn check_launch_policy() -> Result<(), String> {
    allowed_policy()
        .then_some(())
        .ok_or_else(|| nexus_workbench::local_acp::UNAVAILABLE.into())
}

#[cfg(target_os = "linux")]
pub(super) fn prepare_cli_config() -> Option<nexus_desktop_core::agent_cli_config::EmptyConfig> {
    use nexus_desktop_core::agent_cli_config;
    if !agent_cli_config::enabled() {
        return None;
    }
    crate::paths::agent_cli_config_dir()
        .as_deref()
        .and_then(agent_cli_config::EmptyConfig::prepare)
}

#[cfg(test)]
#[path = "local_acp_tests.rs"]
mod tests;
