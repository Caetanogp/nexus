use std::{
    fs::{File, Metadata, OpenOptions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

use nix::libc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CwdIdentity {
    pub device: u64,
    pub inode: u64,
}

pub(super) struct PinnedDirectory(File);

impl PinnedDirectory {
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
            .map(Self)
    }

    pub(super) fn identity(&self) -> io::Result<CwdIdentity> {
        self.0.metadata().map(|metadata| CwdIdentity::of(&metadata))
    }

    pub(super) fn try_clone(&self) -> io::Result<Self> {
        self.0.try_clone().map(Self)
    }

    pub(super) fn proc_path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.0.as_raw_fd()))
    }
}

impl CwdIdentity {
    pub(super) fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[tokio::test]
    async fn agent_spawn_uses_open_directory_after_path_replacement() {
        let tmp = tempfile::tempdir().expect("create cwd fixture");
        let cwd = tmp.path().canonicalize().expect("fixture root").join("checkout");
        let moved = cwd.with_file_name("moved");
        fs::create_dir(&cwd).expect("create verified cwd");
        fs::write(cwd.join("fixture"), "approved cwd").expect("mark verified cwd");
        let pinned = PinnedDirectory::open(&cwd).expect("pin fixture cwd");
        let expected = pinned.identity().expect("read verified identity");
        fs::rename(&cwd, &moved).expect("replace cwd while launch waits");
        fs::create_dir(&cwd).expect("put a different directory at the old path");
        fs::write(cwd.join("fixture"), "replacement cwd").expect("mark replacement");
        let replacement = PinnedDirectory::open(&cwd).expect("open replacement cwd");
        assert!(replacement.identity().expect("read replacement identity") != expected);
        let spec = crate::process::Spawn {
            program: "/bin/cat".into(),
            args: vec!["fixture".into()],
            cwd,
            env: Default::default(),
        };
        let agent = crate::local_acp::spawn::spawn(&spec, Some(&pinned)).expect("spawn offline fixture");
        let output = agent.wait_with_output().await.expect("read fixture cwd");
        assert!(output.status.success());
        assert_eq!(output.stdout, b"approved cwd");
    }
}
