//! macOS: the list of processes (`proc_listallpids`), a process's start time and parent (`proc_pidinfo`), and another
//! process's environment (`sysctl(KERN_PROCARGS2)`).
//! The kernel answers these for this user's processes; another user's process gives an error, and is left out.
#![allow(unsafe_code)]

use std::ffi::c_int;
use std::os::unix::process::CommandExt;

/// Mark inherited descriptors from 3 up to the hard limit close-on-exec.
/// The scan can make about 65,000 fcntl calls per launch. Descriptors at or above 65,536 stay inheritable.
/// A failure other than an unopened descriptor aborts the launch.
pub fn close_inherited_on_exec(command: &mut std::process::Command) {
    const FD_SCAN_LIMIT: libc::rlim_t = 65_536;

    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: limit is a writable rlimit for getrlimit to fill.
    let end = if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } == 0 {
        // An fd already open when the soft limit drops can sit above that limit.
        Ok(limit.rlim_max.max(limit.rlim_cur).min(FD_SCAN_LIMIT) as c_int)
    } else {
        Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EIO))
    };

    // SAFETY: fcntl is async-signal-safe. last_os_error and from_raw_os_error build code-only
    // errors without allocating a message, and raw_os_error reads the code. CLOEXEC keeps
    // Rust's error pipe open until exec.
    unsafe {
        command.pre_exec(move || {
            let end = end.map_err(std::io::Error::from_raw_os_error)?;
            for fd in 3..end {
                if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) == -1 {
                    let error = std::io::Error::last_os_error();
                    if error.raw_os_error() != Some(libc::EBADF) {
                        return Err(error);
                    }
                }
            }
            Ok(())
        });
    }
}

pub(crate) fn pids() -> Vec<u32> {
    // SAFETY: a null buffer asks for the count only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids: Vec<c_int> = vec![0; count + 64];
    let bytes = c_int::try_from(pids.len() * std::mem::size_of::<c_int>()).unwrap_or(c_int::MAX);
    // SAFETY: the buffer holds `bytes` bytes, and the call writes at most that many.
    let filled = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let Ok(filled) = usize::try_from(filled) else {
        return Vec::new();
    };
    pids.truncate(filled.min(pids.len()));
    pids.into_iter()
        .filter_map(|pid| u32::try_from(pid).ok())
        .filter(|pid| *pid > 0)
        .collect()
}

/// Microseconds since the epoch when `pid` started.
pub(crate) fn start_time(pid: u32) -> Option<u64> {
    let info = bsd_info(pid)?;
    Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

/// What the kernel knows of `pid` (`proc_pidinfo(PROC_PIDTBSDINFO)`): its start time and its parent, among others.
pub(crate) fn bsd_info(pid: u32) -> Option<libc::proc_bsdinfo> {
    let pid = c_int::try_from(pid).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = c_int::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `info` holds `size` bytes, and the call writes at most that many.
    let written = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if written != size {
        return None;
    }
    // SAFETY: the call filled the whole struct; a zeroed `proc_bsdinfo` is valid too.
    Some(unsafe { info.assume_init() })
}

pub(crate) fn environ(pid: u32) -> Option<Vec<u8>> {
    let pid = c_int::try_from(pid).ok()?;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: a null buffer asks for the size only; `size` is a valid out pointer.
    let asked = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if asked != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: the buffer holds `size` bytes, and the kernel writes at most that many and updates `size`.
    let read = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if read != 0 {
        return None;
    }
    buffer.truncate(size);
    Some(crate::macos_parse::env_block(&buffer))
}
