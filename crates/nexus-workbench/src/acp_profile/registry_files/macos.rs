use std::{
    fs::{File, symlink_metadata},
    io::{self, ErrorKind},
    path::Path,
    sync::OnceLock,
};

use nix::{
    fcntl::{OFlag, open},
    sys::stat::Mode,
};

#[derive(Clone, Copy)]
pub enum AclPolicy {
    NoExtendedAcl,
    NoExternalWrites,
}

type AclCheck = fn(&File, AclPolicy) -> io::Result<()>;
static ACL_CHECK: OnceLock<AclCheck> = OnceLock::new();

/// Install Desktop's native ACL reader. The registry requires it even when agents run outside the sandbox.
pub fn install_acl_check(check: AclCheck) {
    let _ = ACL_CHECK.set(check);
}

pub fn check_acl(file: &File, policy: AclPolicy) -> io::Result<()> {
    let check = ACL_CHECK.get().ok_or(ErrorKind::Unsupported)?;
    check(file, policy)
}

pub fn check_directory_acl(path: &Path, policy: AclPolicy) -> io::Result<()> {
    let file = open(
        path,
        OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )?;
    check_acl(&File::from(file), policy)
}

pub(super) fn check_registry_ancestors(dir: &Path) -> io::Result<bool> {
    let named = |path: &Path, name: &[u8]| {
        path.file_name()
            .is_some_and(|part| part.as_encoded_bytes().eq_ignore_ascii_case(name))
    };
    let Some(nexus) = dir
        .parent()
        .filter(|parent| named(dir, b"local-acp") && named(parent, b".nexus"))
    else {
        return Ok(false);
    };
    for parent in nexus.ancestors().skip(1) {
        check_directory_acl(parent, AclPolicy::NoExternalWrites)?;
    }
    super::check_owner_permissions(&super::directory_metadata(nexus)?, 0o022)?;
    for directory in [nexus, dir] {
        check_directory_acl(directory, AclPolicy::NoExtendedAcl)?;
    }
    Ok(true)
}

pub(super) fn check_database_file(path: &Path, desktop_registry: bool) -> io::Result<()> {
    if !desktop_registry {
        return super::check_database_metadata(&symlink_metadata(path)?);
    }
    let flags = OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
    let file = File::from(open(path, flags, Mode::empty())?);
    super::check_database_metadata(&file.metadata()?)?;
    check_acl(&file, AclPolicy::NoExtendedAcl)
}
