//! Windows: a child that runs on a restricted copy of this process's token.
//!
//! The copy keeps every group and privilege of the person's token, and lists the same SIDs again as restricting SIDs,
//! plus `NT AUTHORITY\RESTRICTED` (S-1-5-12). Windows checks a restricted token twice, once with its groups and once
//! with its restricting SIDs, and grants only what both allow. So the child reaches everything the person reaches,
//! except what carries a deny entry for RESTRICTED. A process on the person's own token never holds RESTRICTED, so such
//! an entry changes nothing for it.
//!
//! [`close_this_process`] puts that entry on this process's own object, so a restricted child cannot read its memory.

#![allow(unsafe_code)]

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, LocalFree, WAIT_FAILED};
use windows_sys::Win32::Security::Authorization::{
    DENY_ACCESS, EXPLICIT_ACCESS_W, GetSecurityInfo, NO_MULTIPLE_TRUSTEE, SE_KERNEL_OBJECT, SetEntriesInAclW,
    SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACL, AllocateAndInitializeSid, CreateRestrictedToken, DACL_SECURITY_INFORMATION, FreeSid, GetTokenInformation,
    NO_INHERITANCE, PSID, SECURITY_NT_AUTHORITY, SID_AND_ATTRIBUTES, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE,
    TOKEN_GROUPS, TOKEN_QUERY, TOKEN_USER, TokenGroups, TokenUser,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::IsProcessInJob;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess,
    INFINITE, OpenProcessToken, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE, PROCESS_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE, STARTF_USESTDHANDLES, STARTUPINFOW, WaitForSingleObject,
};

/// The well-known SID restricted children carry: `NT AUTHORITY\RESTRICTED`.
pub const RESTRICTED_SID: &str = "S-1-5-12";

const SECURITY_RESTRICTED_CODE_RID: u32 = 12;
const SE_GROUP_ENABLED: u32 = 0x4;
const SE_GROUP_USE_FOR_DENY_ONLY: u32 = 0x10;
const SE_GROUP_INTEGRITY: u32 = 0x20;

/// A handle closed when dropped.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle is open and owned here.
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// `S-1-5-12`, freed when dropped.
struct RestrictedSid(PSID);

impl RestrictedSid {
    fn new() -> io::Result<Self> {
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: the authority is a valid struct and `sid` receives a SID freed in `drop`.
        let made = unsafe {
            AllocateAndInitializeSid(
                &SECURITY_NT_AUTHORITY,
                1,
                SECURITY_RESTRICTED_CODE_RID,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                &mut sid,
            )
        };
        if made == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(sid))
    }
}

impl Drop for RestrictedSid {
    fn drop(&mut self) {
        // SAFETY: the SID came from AllocateAndInitializeSid.
        unsafe { FreeSid(self.0) };
    }
}

/// A token information class read into a buffer of the size Windows asks for.
fn token_information(token: HANDLE, class: i32) -> io::Result<Vec<u64>> {
    let mut size = 0u32;
    // SAFETY: a null buffer of length 0 asks only for the size.
    unsafe { GetTokenInformation(token, class, std::ptr::null_mut(), 0, &mut size) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    // u64 words keep the buffer aligned for the structs read from it.
    let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
    // SAFETY: the buffer holds `size` bytes.
    if unsafe { GetTokenInformation(token, class, buffer.as_mut_ptr().cast(), size, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// The restricted copy of this process's primary token.
fn restricted_token() -> io::Result<Owned> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process, and `token` receives a handle closed by `Owned`.
    if unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_QUERY,
            &mut token,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let token = Owned(token);
    let user = token_information(token.0, TokenUser)?;
    let groups = token_information(token.0, TokenGroups)?;
    let restricted = RestrictedSid::new()?;
    // SAFETY: the buffers hold the structs these classes name; their SIDs point into the same buffers, which outlive
    // every use below.
    let mut sids: Vec<SID_AND_ATTRIBUTES> = unsafe {
        let user = &*user.as_ptr().cast::<TOKEN_USER>();
        let groups = &*groups.as_ptr().cast::<TOKEN_GROUPS>();
        let groups = std::slice::from_raw_parts(groups.Groups.as_ptr(), groups.GroupCount as usize);
        std::iter::once(user.User.Sid)
            .chain(
                groups
                    .iter()
                    .filter(|group| {
                        group.Attributes & SE_GROUP_ENABLED != 0
                            && group.Attributes & (SE_GROUP_USE_FOR_DENY_ONLY | SE_GROUP_INTEGRITY) == 0
                    })
                    .map(|group| group.Sid),
            )
            .chain(std::iter::once(restricted.0))
            .map(|sid| SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: 0,
            })
            .collect()
    };
    let count = u32::try_from(sids.len()).map_err(io::Error::other)?;
    let mut copy: HANDLE = std::ptr::null_mut();
    // SAFETY: `sids` holds `count` valid entries; nothing is disabled or deleted.
    let made = unsafe {
        CreateRestrictedToken(
            token.0,
            0,
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            count,
            sids.as_mut_ptr(),
            &mut copy,
        )
    };
    if made == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Owned(copy))
}

/// Runs `command_line` (program and arguments, quoted as Windows parses them) on the restricted token, with this
/// process's standard handles, environment and folder, and no window. Waits for it and returns its exit code.
pub fn run_restricted(command_line: &OsStr) -> io::Result<u32> {
    let token = restricted_token()?;
    let mut line: Vec<u16> = command_line.encode_wide().chain(Some(0)).collect();
    // SAFETY: a zeroed STARTUPINFOW is valid once its size is set.
    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = u32::try_from(std::mem::size_of::<STARTUPINFOW>()).map_err(io::Error::other)?;
    startup.dwFlags = STARTF_USESTDHANDLES;
    // SAFETY: GetStdHandle only reads this process's handles. They were inherited, so they are inheritable.
    unsafe {
        startup.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        startup.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    }
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: `line` is a writable, NUL-terminated buffer; null environment and folder are this process's own.
    let started = unsafe {
        CreateProcessAsUserW(
            token.0,
            std::ptr::null(),
            line.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
            CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            std::ptr::null(),
            std::ptr::null(),
            &startup,
            &mut process,
        )
    };
    if started == 0 {
        return Err(io::Error::last_os_error());
    }
    let child = Owned(process.hProcess);
    drop(Owned(process.hThread));
    // SAFETY: the process handle is open.
    if unsafe { WaitForSingleObject(child.0, INFINITE) } == WAIT_FAILED {
        return Err(io::Error::last_os_error());
    }
    let mut code = 0u32;
    // SAFETY: the process handle is open and has ended.
    if unsafe { GetExitCodeProcess(child.0, &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(code)
}

/// Whether this process is in a Job Object.
pub fn in_job() -> bool {
    let mut inside = 0;
    // SAFETY: the pseudo handle of this process; a null job asks about any job.
    let asked = unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut inside) };
    asked != 0 && inside != 0
}

/// Denies RESTRICTED the access to this process that reads or changes its memory, or starts code in it.
pub fn close_this_process() -> io::Result<()> {
    let restricted = RestrictedSid::new()?;
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: the pseudo handle of this process; `descriptor` owns `dacl` and is freed below.
    let read = unsafe {
        GetSecurityInfo(
            GetCurrentProcess(),
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if read != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(read as i32));
    }
    let entry = EXPLICIT_ACCESS_W {
        grfAccessPermissions: PROCESS_VM_READ
            | PROCESS_VM_WRITE
            | PROCESS_VM_OPERATION
            | PROCESS_CREATE_THREAD
            | PROCESS_DUP_HANDLE,
        grfAccessMode: DENY_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
            ptstrName: restricted.0.cast(),
        },
    };
    let mut merged: *mut ACL = std::ptr::null_mut();
    // SAFETY: one valid entry, the current DACL (null is allowed), and `merged` receives a LocalAlloc'd ACL.
    let built = unsafe { SetEntriesInAclW(1, &entry, dacl, &mut merged) };
    let result = if built == ERROR_SUCCESS {
        // SAFETY: `merged` is a valid ACL for this process's object.
        let set = unsafe {
            SetSecurityInfo(
                GetCurrentProcess(),
                SE_KERNEL_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                merged,
                std::ptr::null(),
            )
        };
        if set == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(set as i32))
        }
    } else {
        Err(io::Error::from_raw_os_error(built as i32))
    };
    // SAFETY: both were allocated by the calls above with LocalAlloc; null is fine to pass.
    unsafe {
        LocalFree(merged.cast());
        LocalFree(descriptor);
    }
    result
}
