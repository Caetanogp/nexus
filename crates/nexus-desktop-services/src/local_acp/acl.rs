use std::{
    fs::File,
    io::{self, ErrorKind},
    os::fd::AsRawFd,
    ptr::{self, NonNull},
};

use libc::{c_int, c_void, uid_t};
use nexus_workbench::acp_profile::registry_files::{AclPolicy, install_acl_check};

// From <sys/acl.h>. On directories, write and append also allow adding files and subdirectories.
const ACL_TYPE_EXTENDED: c_int = 0x100;
const ACL_FIRST_ENTRY: c_int = 0;
const ACL_NEXT_ENTRY: c_int = -1;
const ACL_EXTENDED_ALLOW: c_int = 1;
const ACL_EXTENDED_DENY: c_int = 2;
const MUTATING_PERMISSIONS: u64 =
    (1 << 2) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 8) | (1 << 10) | (1 << 12) | (1 << 13);

unsafe extern "C" {
    fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
    fn acl_free(object: *mut c_void) -> c_int;
    fn acl_get_entry(acl: *mut c_void, index: c_int, entry: *mut *mut c_void) -> c_int;
    fn acl_get_tag_type(entry: *mut c_void, tag: *mut c_int) -> c_int;
    fn acl_get_permset_mask_np(entry: *mut c_void, mask: *mut u64) -> c_int;
    fn acl_get_qualifier(entry: *mut c_void) -> *mut c_void;
    fn mbr_uid_to_uuid(uid: uid_t, uuid: *mut u8) -> c_int;
}

struct AclAllocation(NonNull<c_void>);

impl Drop for AclAllocation {
    fn drop(&mut self) {
        // SAFETY: the ACL library allocated this object and this wrapper owns it.
        unsafe { acl_free(self.0.as_ptr()) };
    }
}

pub(super) fn install() {
    install_acl_check(check);
}

fn check(file: &File, policy: AclPolicy) -> io::Result<()> {
    // SAFETY: file keeps the descriptor open for the duration of the call.
    let acl = unsafe { acl_get_fd_np(file.as_raw_fd(), ACL_TYPE_EXTENDED) };
    let Some(acl) = NonNull::new(acl).map(AclAllocation) else {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(libc::ENOENT) {
            Ok(())
        } else {
            Err(error)
        };
    };
    match policy {
        AclPolicy::NoExtendedAcl => Err(ErrorKind::PermissionDenied.into()),
        AclPolicy::NoExternalWrites => check_ancestor(&acl),
    }
}

fn check_ancestor(acl: &AclAllocation) -> io::Result<()> {
    let mut selector = ACL_FIRST_ENTRY;
    loop {
        let mut entry = ptr::null_mut();
        // SAFETY: acl is a live ACL, and entry points to a writable slot for a borrowed entry.
        if unsafe { acl_get_entry(acl.0.as_ptr(), selector, &mut entry) } != 0 {
            let error = io::Error::last_os_error();
            // Darwin returns EINVAL when there are no more entries.
            return if error.raw_os_error() == Some(libc::EINVAL) {
                Ok(())
            } else {
                Err(error)
            };
        }
        check_entry(entry)?;
        selector = ACL_NEXT_ENTRY;
    }
}

fn check_entry(entry: *mut c_void) -> io::Result<()> {
    let mut tag = 0;
    // SAFETY: the caller got this entry from a live ACL. The output points to a writable tag.
    if unsafe { acl_get_tag_type(entry, &mut tag) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if tag == ACL_EXTENDED_DENY {
        return Ok(());
    }
    if tag != ACL_EXTENDED_ALLOW {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut mask = 0;
    // SAFETY: the entry is live and the output points to a writable permission mask.
    if unsafe { acl_get_permset_mask_np(entry, &mut mask) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if mask & MUTATING_PERMISSIONS == 0 {
        return Ok(());
    }
    // SAFETY: the allow entry is live. Its qualifier is an independently allocated uuid_t.
    let principal = unsafe { acl_get_qualifier(entry) };
    let principal = NonNull::new(principal)
        .map(AclAllocation)
        .ok_or_else(io::Error::last_os_error)?;
    let mut user = [0u8; 16];
    // SAFETY: geteuid needs no pointers. user has room for the 16 bytes mbr_uid_to_uuid writes.
    let status = unsafe { mbr_uid_to_uuid(libc::geteuid(), user.as_mut_ptr()) };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status));
    }
    // SAFETY: the qualifier points to a live uuid_t, and a byte array has no alignment requirement.
    if unsafe { *principal.0.cast::<[u8; 16]>().as_ptr() } != user {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}
