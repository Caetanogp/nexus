use std::{
    fs::{DirBuilder, OpenOptions},
    io::{self, ErrorKind, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[cfg(target_os = "macos")]
use nexus_workbench::acp_profile::registry_files::{AclPolicy, check_acl, check_directory_acl};
use nexus_workbench::acp_profile::registry_files::{
    check_directory_path, check_owner_permissions, check_private_directory, check_profile_database, directory_metadata,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::{DATABASE_ERROR, IDENTITY_ERROR};
use crate::paths;

pub fn installation(data: &Path) -> Result<Uuid, String> {
    let home = paths::local_acp_home().ok_or(IDENTITY_ERROR)?;
    installation_in(&installation_directory(&home, data, true)?)
}

/// Verify the current identity without recreating missing installation data.
pub fn current_installation(data: &Path) -> Result<Uuid, String> {
    let home = paths::local_acp_home().ok_or(IDENTITY_ERROR)?;
    let dir = installation_directory(&home, data, false)?;
    read_id(&dir).map_err(|_| IDENTITY_ERROR.into())
}

pub fn profile_database() -> Result<PathBuf, &'static str> {
    profile_database_path(&paths::local_acp_home().ok_or(DATABASE_ERROR)?, true)
}

pub fn existing_profile_database() -> Result<PathBuf, &'static str> {
    profile_database_path(&paths::local_acp_home().ok_or(DATABASE_ERROR)?, false)
}

pub(super) fn profile_database_path(home: &Path, create: bool) -> Result<PathBuf, &'static str> {
    let home = home.canonicalize().map_err(|_| DATABASE_ERROR)?;
    let registry = paths::local_acp_dir(&home);
    prepare_registry(&home, &registry, create).map_err(|_| DATABASE_ERROR)?;
    let path = registry.join("profiles.sqlite3");
    check_profile_database(&path, create).map_err(|_| DATABASE_ERROR)?;
    if create {
        match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(DATABASE_ERROR),
        }
        check_profile_database(&path, false).map_err(|_| DATABASE_ERROR)?;
    }
    Ok(path)
}

pub(super) fn installation_directory(home: &Path, data: &Path, create: bool) -> Result<PathBuf, String> {
    let resolved_home = home.canonicalize().map_err(|_| IDENTITY_ERROR)?;
    let data = std::path::absolute(data).map_err(|_| IDENTITY_ERROR)?;
    #[cfg(target_os = "macos")]
    if data.starts_with("/System/Volumes/Data") {
        return Err(IDENTITY_ERROR.into());
    }
    let data = match data.strip_prefix(home) {
        Ok(relative) => resolved_home.join(relative),
        Err(_) => data,
    };
    let data: PathBuf = data.components().collect();
    // Resolve only the home alias. The data folder cannot select another store through a link.
    check_directory_path(&data).map_err(|_| IDENTITY_ERROR)?;
    // On macOS a different spelling can reach the same directory on a case-insensitive volume.
    #[cfg(target_os = "macos")]
    if data.starts_with("/System/Volumes/Data") || data.canonicalize().map_err(|_| IDENTITY_ERROR)? != data {
        return Err(IDENTITY_ERROR.into());
    }
    let hash = Sha256::digest(data.as_os_str().as_encoded_bytes());
    let name: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();

    let registry = paths::local_acp_dir(&resolved_home);
    prepare_registry(&resolved_home, &registry, create)?;
    let dir = registry.join(name);
    prepare_private_directory(&dir, create)?;
    Ok(dir)
}

fn prepare_registry(home: &Path, path: &Path, create: bool) -> Result<(), String> {
    check_directory_path(home).map_err(|_| IDENTITY_ERROR)?;
    #[cfg(target_os = "macos")]
    {
        super::install_registry_acl_check();
        for ancestor in home.ancestors() {
            check_directory_acl(ancestor, AclPolicy::NoExternalWrites).map_err(|_| IDENTITY_ERROR)?;
        }
    }
    let nexus = path.parent().ok_or(IDENTITY_ERROR)?;
    prepare_directory(nexus, create).map_err(|_| IDENTITY_ERROR)?;
    let metadata = directory_metadata(nexus).map_err(|_| IDENTITY_ERROR)?;
    // Existing CLI installations may have a .nexus directory that other accounts can traverse.
    check_owner_permissions(&metadata, 0o022).map_err(|_| IDENTITY_ERROR)?;
    #[cfg(target_os = "macos")]
    {
        check_directory_acl(nexus, AclPolicy::NoExtendedAcl).map_err(|_| IDENTITY_ERROR)?;
        crate::agent_sandbox::check_reopened_nexus_folders(nexus, false).map_err(|_| IDENTITY_ERROR)?;
    }
    prepare_private_directory(path, create)
}

fn prepare_directory(path: &Path, create: bool) -> io::Result<()> {
    match directory_metadata(path) {
        Err(error) if create && error.kind() == ErrorKind::NotFound => {
            match DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            directory_metadata(path)?;
        }
        result => {
            result?;
        }
    }
    Ok(())
}

fn prepare_private_directory(path: &Path, create: bool) -> Result<(), String> {
    prepare_directory(path, create).map_err(|_| IDENTITY_ERROR)?;
    if check_private_directory(path).is_err() {
        return Err(format!(
            "Use a directory owned by your account with no group or other access at {}.",
            path.display()
        ));
    }
    #[cfg(target_os = "macos")]
    check_directory_acl(path, AclPolicy::NoExtendedAcl).map_err(|_| IDENTITY_ERROR)?;
    Ok(())
}

pub(super) fn installation_in(dir: &Path) -> Result<Uuid, String> {
    let path = dir.join("installation");
    match read_id(dir) {
        Ok(id) => return Ok(id),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(IDENTITY_ERROR.into()),
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| IDENTITY_ERROR)?;
    #[cfg(target_os = "macos")]
    check_acl(file.as_file(), AclPolicy::NoExtendedAcl).map_err(|_| IDENTITY_ERROR)?;
    let id = Uuid::new_v4();
    write!(file, "{id}").map_err(|_| IDENTITY_ERROR)?;
    file.as_file().sync_all().map_err(|_| IDENTITY_ERROR)?;
    match file.persist_noclobber(&path) {
        Ok(_) => Ok(id),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => read_id(dir).map_err(|_| IDENTITY_ERROR.into()),
        Err(_) => Err(IDENTITY_ERROR.into()),
    }
}

fn read_id(dir: &Path) -> io::Result<Uuid> {
    let path = dir.join("installation");
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(ErrorKind::InvalidData.into());
    }
    check_owner_permissions(&metadata, 0o077)?;
    #[cfg(target_os = "macos")]
    check_acl(&file, AclPolicy::NoExtendedAcl)?;
    let mut value = String::new();
    file.take(64).read_to_string(&mut value)?;
    Uuid::parse_str(&value)
        .ok()
        .filter(|id| !id.is_nil())
        .ok_or_else(|| ErrorKind::InvalidData.into())
}
