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

const IDENTITY_ERROR: &str = "The local ACP installation identity is unavailable.";

pub fn installation(dir: &Path) -> Result<Uuid, String> {
    use std::io::Write as _;
    #[cfg(target_os = "linux")]
    {
        if let Err(error) = std::fs::symlink_metadata(dir)
            && error.kind() == std::io::ErrorKind::NotFound
        {
            nexus_client::config::create_private_dir(dir).map_err(|_| IDENTITY_ERROR)?;
        }
        check_installation_dir(dir)?;
    }
    let path = dir.join("installation");
    match read_id(dir) {
        Ok(id) => return Ok(id),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(IDENTITY_ERROR.into()),
    }
    #[cfg(not(target_os = "linux"))]
    nexus_client::config::create_private_dir(dir).map_err(|_| IDENTITY_ERROR)?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| IDENTITY_ERROR)?;
    let id = Uuid::new_v4();
    write!(file, "{id}").map_err(|_| IDENTITY_ERROR)?;
    file.as_file().sync_all().map_err(|_| IDENTITY_ERROR)?;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(id),
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
            read_id(dir).map_err(|_| IDENTITY_ERROR.into())
        }
        Err(_) => Err(IDENTITY_ERROR.into()),
    }
}

/// Verify the current identity without recreating missing installation data.
pub fn current_installation(dir: &Path) -> Result<Uuid, String> {
    #[cfg(target_os = "linux")]
    check_installation_dir(dir)?;
    read_id(dir).map_err(|_| IDENTITY_ERROR.into())
}

fn read_id(dir: &Path) -> std::io::Result<Uuid> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(dir.join("installation"))?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || !owner_only(&metadata) {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut value = String::new();
    file.take(64).read_to_string(&mut value)?;
    Uuid::parse_str(&value)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(|| std::io::ErrorKind::InvalidData.into())
}

#[cfg(target_os = "linux")]
fn check_installation_dir(dir: &Path) -> Result<(), String> {
    let metadata = std::fs::symlink_metadata(dir).map_err(|_| IDENTITY_ERROR)?;
    if !metadata.is_dir() || !owner_only(&metadata) {
        return Err(format!(
            "Use a directory owned by your account with no group or other access at {}.",
            dir.display()
        ));
    }
    Ok(())
}

fn owner_only(metadata: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid reads the process identity and does not use any pointers.
        let user = unsafe { libc::geteuid() };
        metadata.uid() == user && metadata.mode() & 0o077 == 0
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = metadata;
        true
    }
}

/// Refuse a registry path redirected outside the private installation directory.
pub fn profile_database(dir: &Path) -> Result<std::path::PathBuf, &'static str> {
    profile_database_path(dir, true)
}

pub fn existing_profile_database(dir: &Path) -> Result<std::path::PathBuf, &'static str> {
    profile_database_path(dir, false)
}

fn profile_database_path(dir: &Path, create: bool) -> Result<std::path::PathBuf, &'static str> {
    const ERROR: &str = "The local ACP profile database is unavailable.";
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

        check_installation_dir(dir).map_err(|_| ERROR)?;
        let path = dir.join("profiles.sqlite3");
        if create {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(ERROR),
            }
        }
        // SAFETY: geteuid reads the process identity and does not use any pointers.
        let user = unsafe { libc::geteuid() };
        for name in [
            "profiles.sqlite3",
            "profiles.sqlite3-journal",
            "profiles.sqlite3-wal",
            "profiles.sqlite3-shm",
        ] {
            match std::fs::symlink_metadata(dir.join(name)) {
                Ok(metadata)
                    if metadata.is_file()
                        && metadata.uid() == user
                        && metadata.nlink() == 1
                        && metadata.mode() & 0o022 == 0 => {}
                Err(error) if name != "profiles.sqlite3" && error.kind() == std::io::ErrorKind::NotFound => {}
                Ok(_) | Err(_) => return Err(ERROR),
            }
        }
        Ok(path)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dir, create);
        Err(ERROR)
    }
}

pub fn allowed_policy() -> bool {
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

#[cfg(all(test, target_os = "linux"))]
#[test]
fn installation_checks_directory_privacy_before_reading_the_saved_id() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().expect("local ACP parent");
    let dir = root.path().join("local-acp");
    let id = installation(&dir).expect("create the installation in a private directory");
    assert_eq!(
        std::fs::metadata(&dir)
            .expect("read directory mode")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        installation(&dir).expect("read the existing ID in the private directory"),
        id
    );

    let link = root.path().join("link");
    symlink(&dir, &link).expect("link to the private directory");
    assert!(installation(&link).is_err());

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))
        .expect("make the existing directory permissive");
    let error = installation(&dir).expect_err("refuse the existing ID in a permissive directory");
    assert!(error.contains("no group or other access"), "{error}");
    assert_eq!(
        std::fs::metadata(&dir)
            .expect("read directory mode")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("installation")).expect("read the untouched file"),
        id.to_string()
    );
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn installation_refuses_links_and_non_regular_identity_files() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().expect("private parent");
    let dir = root.path().join("local-acp");
    nexus_client::config::create_private_dir(&dir).expect("private directory");
    let path = dir.join("installation");
    let target = root.path().join("external");
    symlink(&target, &path).expect("dangling link");
    assert!(installation(&dir).is_err());
    assert!(!target.exists());
    std::fs::write(&target, Uuid::new_v4().to_string()).expect("external ID");
    assert!(installation(&dir).is_err());
    std::fs::remove_file(&path).expect("remove fixture link");
    std::fs::create_dir(&path).expect("non-regular ID");
    assert!(installation(&dir).is_err());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn concurrent_installations_share_the_persisted_identity() {
    let root = tempfile::tempdir().expect("private parent");
    let dir = root.path().join("local-acp");
    nexus_client::config::create_private_dir(&dir).expect("private directory");
    let barrier = std::sync::Barrier::new(2);
    let open = || {
        barrier.wait();
        installation(&dir).expect("open installation")
    };
    let (first, second) = std::thread::scope(|scope| {
        let other = scope.spawn(open);
        (open(), other.join().expect("join installer"))
    });
    assert_eq!(first, second);
    assert_eq!(installation(&dir).expect("reopen"), first);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn a_profile_registry_must_stay_in_the_private_installation() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().expect("private parent");
    let dir = root.path().join("local-acp");
    installation(&dir).expect("private installation");
    let path = dir.join("profiles.sqlite3");
    let outside = root.path().join("outside");
    assert!(existing_profile_database(&dir).is_err());
    assert!(!path.exists());
    symlink(&outside, &path).expect("redirect registry");
    assert!(profile_database(&dir).is_err());
    assert!(!outside.exists());
    std::fs::remove_file(path).expect("remove fixture link");
    let path = profile_database(&dir).expect("create private registry");
    assert_eq!(existing_profile_database(&dir).expect("registry"), path);
    symlink(&outside, dir.join("profiles.sqlite3-journal")).expect("redirect rollback journal");
    assert!(existing_profile_database(&dir).is_err());
}
