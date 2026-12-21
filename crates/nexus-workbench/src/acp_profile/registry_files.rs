//! File checks for the Desktop-owned ACP registry.

use std::{
    fs::{Metadata, symlink_metadata},
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};

pub fn directory_metadata(path: &Path) -> io::Result<Metadata> {
    let metadata = symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(metadata)
}

/// Check each directory in an absolute path whose home prefix was already resolved.
pub fn check_directory_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return Err(ErrorKind::InvalidInput.into());
    }
    let ancestors: Vec<_> = path.ancestors().collect();
    for directory in ancestors.into_iter().rev() {
        directory_metadata(directory)?;
    }
    Ok(())
}

pub fn check_owner_permissions(metadata: &Metadata, forbidden_mode: u32) -> io::Result<()> {
    if metadata.uid() != nix::unistd::geteuid().as_raw() || metadata.mode() & forbidden_mode != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub fn check_private_directory(path: &Path) -> io::Result<()> {
    let metadata = directory_metadata(path)?;
    #[cfg(target_os = "macos")]
    if metadata.mode() & 0o7777 != 0o700 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    check_owner_permissions(&metadata, 0o077)
}

/// Check the registry and its side files before SQLite opens them.
pub fn check_profile_database(path: &Path, allow_missing: bool) -> io::Result<()> {
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    check_directory_path(dir)?;
    check_private_directory(dir)?;
    #[cfg(target_os = "macos")]
    let desktop_registry = macos::check_registry_ancestors(dir)?;

    // The checks and SQLite's open are separate operations. The shared sandbox
    // denies sandboxed agents access to this directory.
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut file = name.to_os_string();
        file.push(suffix);
        let file = dir.join(file);
        #[cfg(target_os = "macos")]
        let result = macos::check_database_file(&file, desktop_registry);
        #[cfg(target_os = "linux")]
        let result = symlink_metadata(&file).and_then(|metadata| check_database_metadata(&metadata));
        match result {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound && (allow_missing || !suffix.is_empty()) => {}
            Err(_) => return Err(ErrorKind::InvalidData.into()),
        }
    }
    Ok(())
}

fn check_database_metadata(metadata: &Metadata) -> io::Result<()> {
    if !metadata.is_file() || metadata.nlink() != 1 {
        return Err(ErrorKind::InvalidData.into());
    }
    check_owner_permissions(metadata, 0o022)
}

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{AclPolicy, check_acl, check_directory_acl, install_acl_check};
