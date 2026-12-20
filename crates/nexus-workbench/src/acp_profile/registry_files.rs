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

pub fn owned_by_user(metadata: &Metadata) -> bool {
    metadata.uid() == nix::unistd::geteuid().as_raw()
}

pub fn owner_only(metadata: &Metadata) -> bool {
    owned_by_user(metadata) && metadata.mode() & 0o077 == 0
}

/// Check the registry and its side files before SQLite opens them.
pub fn check_profile_database(path: &Path, allow_missing: bool) -> io::Result<()> {
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    check_directory_path(dir)?;
    if !owner_only(&directory_metadata(dir)?) {
        return Err(ErrorKind::PermissionDenied.into());
    }

    // The checks and SQLite's open are separate operations. On Linux, the sandbox
    // keeps agents out of this directory. The macOS wrapper still needs to support custom ACP.
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut file = name.to_os_string();
        file.push(suffix);
        match symlink_metadata(dir.join(file)) {
            Ok(metadata)
                if metadata.is_file()
                    && owned_by_user(&metadata)
                    && metadata.nlink() == 1
                    && metadata.mode() & 0o022 == 0 => {}
            Err(error) if error.kind() == ErrorKind::NotFound && (allow_missing || !suffix.is_empty()) => {}
            Ok(_) | Err(_) => return Err(ErrorKind::InvalidData.into()),
        }
    }
    Ok(())
}
