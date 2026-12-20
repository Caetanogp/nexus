#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};

fn list_fds(apply_hook: bool) -> Vec<i32> {
    // A test program on Unix, where no console rule is needed.
    #[allow(clippy::disallowed_methods)]
    let mut command = Command::new("/bin/ls");
    command.args(["-1", "/dev/fd"]).env_clear().stdin(Stdio::null());
    if apply_hook {
        nexus_process_tree::close_inherited_on_exec(&mut command);
    }
    let output = command.output().unwrap_or_else(|error| panic!("list /dev/fd: {error}"));
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap_or_else(|error| panic!("decode /dev/fd: {error}"));
    let mut fds: Vec<i32> = stdout
        .lines()
        .map(|fd| {
            fd.parse()
                .unwrap_or_else(|error| panic!("parse descriptor {fd}: {error}"))
        })
        .collect();
    fds.sort_unstable();
    fds
}

#[test]
#[allow(unsafe_code)]
fn inherited_descriptors_close_on_exec() {
    let file = File::open("/dev/null").unwrap_or_else(|error| panic!("open /dev/null: {error}"));
    // SAFETY: file holds a live descriptor. F_DUPFD returns a new owned fd with CLOEXEC clear.
    // Use a minimum of 10 so the listing cannot reuse this fd after exec closes it.
    let extra = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 10) };
    assert!(extra >= 0, "duplicate descriptor: {}", std::io::Error::last_os_error());
    // SAFETY: F_DUPFD succeeded and transferred ownership of the new fd.
    let extra = unsafe { OwnedFd::from_raw_fd(extra) };
    let inherited = list_fds(false);
    assert!(inherited.contains(&extra.as_raw_fd()), "descriptors: {inherited:?}");

    let fds = list_fds(true);
    // ls can open descriptors below 10 while listing /dev/fd.
    assert!(fds.starts_with(&[0, 1, 2]), "descriptors: {fds:?}");
    assert!(!fds.contains(&extra.as_raw_fd()), "descriptors: {fds:?}");
    assert!(fds.iter().all(|&fd| fd < 10), "descriptors: {fds:?}");
}
