//! Linux: a child that gets SIGTERM when the thread that started it ends (`PR_SET_PDEATHSIG`).
#![allow(unsafe_code)]

use std::os::unix::process::CommandExt;

/// Makes the child `command` starts get SIGTERM when its parent ends, the app's crash included, so it can run its own
/// cleanup (Claude Code ends its MCP servers on SIGTERM). The kernel sends it when the *thread* that forked the child
/// ends, not the process: start the child from a thread that lives as long as the process. The setting survives the
/// child's `exec` (of `nice`, then of the agent), and is cleared in the processes the child forks.
///
/// When the parent already ended before the setting took hold, the child does not start (`ESRCH`).
pub fn term_on_parent_death(command: &mut std::process::Command) {
    let parent = libc::pid_t::try_from(std::process::id()).unwrap_or(0);
    // SAFETY: the closure runs in the child between fork and exec. It calls only prctl and getppid, which are
    // async-signal-safe, and allocates nothing (the error is a raw OS code).
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM, 0, 0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

/// Keeps other processes of the same user from attaching to this one or reading its memory (`PR_SET_DUMPABLE` 0):
/// only a process with `CAP_SYS_PTRACE` can then. It also turns off this process's core dumps.
pub fn not_dumpable() -> std::io::Result<()> {
    // SAFETY: prctl with these arguments only changes a flag of this process.
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}
