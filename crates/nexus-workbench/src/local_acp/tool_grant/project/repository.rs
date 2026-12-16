use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Stdio,
};

use nexus_agent_memory::Repository;

use super::BindingScope;
use nix::{
    libc,
    sys::memfd::{MFdFlags, memfd_create},
};

use crate::{
    local_acp::{CwdIdentity, cwd::PinnedDirectory},
    process,
};

const GIT_METADATA_LIMIT: u64 = 256 * 1024;

const GIT: &str = "/usr/bin/git";
const GIT_REQUIRED: &str = "Install executable Git at /usr/bin/git to use local ACP memory.";
const COMMON_CONFIG: &str = "Set one direct origin in the common Git config and remove config includes and URL rewrites to use local ACP memory.";
const WORKTREE_CONFIG: &str = "Keep origin in the common Git config and remove identity overrides and includes from config.worktree to use local ACP memory.";

pub(super) enum GitLookupError {
    Unavailable,
    Unsupported(&'static str),
}

impl From<io::Error> for GitLookupError {
    fn from(_: io::Error) -> Self {
        Self::Unavailable
    }
}

pub(super) struct GitIdentity {
    pub(super) repository: Repository,
    common: PathBuf,
    common_identity: CwdIdentity,
    checkout: PathBuf,
    checkout_identity: CwdIdentity,
    gitfile: Option<GitfileMetadata>,
    // Keep the verified objects open so replacements cannot reuse their inode numbers.
    _common_pin: PinnedDirectory,
    _checkout_pin: PinnedDirectory,
}

struct GitfileMetadata {
    linked: bool,
    dot_git: CwdIdentity,
    control: CwdIdentity,
    _dot_git_pin: File,
    control_pin: PinnedDirectory,
}

impl PartialEq for GitfileMetadata {
    fn eq(&self, other: &Self) -> bool {
        self.linked == other.linked && self.dot_git == other.dot_git && self.control == other.control
    }
}

impl PartialEq for GitIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.same_repository(other)
            && self.checkout == other.checkout
            && self.checkout_identity == other.checkout_identity
            && self.gitfile == other.gitfile
    }
}

impl GitIdentity {
    pub(super) fn capture(
        root: &Path,
        root_pin: &PinnedDirectory,
        scope: BindingScope,
    ) -> Result<Option<Self>, GitLookupError> {
        let mut directory = root_pin.try_clone()?;
        for checkout in root.ancestors() {
            let pinned = directory.proc_path();
            if pinned.canonicalize()? != checkout {
                return Err(GitLookupError::Unavailable);
            }
            let dot_git = pinned.join(".git");
            match fs::symlink_metadata(&dot_git) {
                Ok(metadata) if metadata.is_dir() => {
                    let common = PinnedDirectory::open(&dot_git)?;
                    if common.identity()? != CwdIdentity::of(&metadata) {
                        return Err(GitLookupError::Unavailable);
                    }
                    return Self::from_common(checkout, directory, common, None, scope).map(Some);
                }
                Ok(metadata) if metadata.is_file() => {
                    let (control, dot_git_pin) = read_file(&dot_git)?.ok_or_else(invalid_metadata)?;
                    let dot_git_identity = CwdIdentity::of(&dot_git_pin.metadata()?);
                    if dot_git_identity != CwdIdentity::of(&metadata) {
                        return Err(GitLookupError::Unavailable);
                    }
                    let control = control
                        .trim()
                        .strip_prefix("gitdir:")
                        .ok_or_else(invalid_metadata)?
                        .trim();
                    let control = PinnedDirectory::open(&pinned.join(control))?;
                    let (common, linked) = match read_file(&control.proc_path().join("commondir"))? {
                        Some((path, _)) => (linked_common(&control, checkout, dot_git_identity, &path)?, true),
                        None => {
                            verify_standalone_gitdir(&control)?;
                            (control.try_clone()?, false)
                        }
                    };
                    let gitfile = GitfileMetadata {
                        linked,
                        dot_git: dot_git_identity,
                        control: control.identity()?,
                        _dot_git_pin: dot_git_pin,
                        control_pin: control,
                    };
                    return Self::from_common(checkout, directory, common, Some(gitfile), scope).map(Some);
                }
                Ok(_) => return Err(GitLookupError::Unavailable),
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                Err(error) => return Err(error.into()),
            }
            if checkout.parent().is_some() {
                directory = PinnedDirectory::open(&pinned.join(".."))?;
            }
        }
        Ok(None)
    }

    pub(super) fn linked(&self) -> bool {
        self.gitfile.as_ref().is_some_and(|gitfile| gitfile.linked)
    }

    pub(super) fn same_repository(&self, other: &Self) -> bool {
        self.same_common_directory(other) && self.repository == other.repository
    }

    pub(super) fn same_common_directory(&self, other: &Self) -> bool {
        self.common == other.common && self.common_identity == other.common_identity
    }

    fn from_common(
        checkout: &Path,
        directory: PinnedDirectory,
        common: PinnedDirectory,
        gitfile: Option<GitfileMetadata>,
        scope: BindingScope,
    ) -> Result<Self, GitLookupError> {
        let pinned = common.proc_path();
        let common_path = pinned.canonicalize()?;
        let origin = match scope {
            BindingScope::Folder => None,
            BindingScope::Repository => {
                let config = git_config(&pinned.join("config"), ConfigScope::Common)?;
                if config.worktree_config {
                    let control = gitfile.as_ref().map_or(&common, |metadata| &metadata.control_pin);
                    git_config(&control.proc_path().join("config.worktree"), ConfigScope::Worktree)?;
                }
                config.origin
            }
        };
        Ok(Self {
            repository: Repository::from_verified_git(checkout, &common_path, origin.as_deref()),
            common: common_path,
            common_identity: common.identity()?,
            checkout: checkout.into(),
            checkout_identity: directory.identity()?,
            gitfile,
            _common_pin: common,
            _checkout_pin: directory,
        })
    }
}

#[derive(Clone, Copy)]
enum ConfigScope {
    Common,
    Worktree,
}

impl ConfigScope {
    fn refusal(self) -> GitLookupError {
        GitLookupError::Unsupported(match self {
            Self::Common => COMMON_CONFIG,
            Self::Worktree => WORKTREE_CONFIG,
        })
    }
}

#[derive(Default)]
struct GitConfig {
    origin: Option<String>,
    worktree_config: bool,
}

fn git_config(path: &Path, scope: ConfigScope) -> Result<GitConfig, GitLookupError> {
    let config = read_file(path).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData || error.raw_os_error() == Some(libc::ELOOP) {
            scope.refusal()
        } else {
            error.into()
        }
    })?;
    let Some((config, _)) = config else {
        return Ok(GitConfig::default());
    };
    let entries = git_config_entries(&config, scope, GIT)?;
    let mut origin = None;
    let mut worktree_config = None;
    for entry in entries.split_terminator('\0') {
        let (key, value) = entry.split_once('\n').unwrap_or((entry, ""));
        if key.starts_with("include.")
            || key.starts_with("includeif.")
            || (key.starts_with("url.") && key.ends_with(".insteadof"))
        {
            return Err(scope.refusal());
        }
        match key {
            "remote.origin.url" => {
                if matches!(scope, ConfigScope::Worktree)
                    || origin.is_some()
                    || value.is_empty()
                    || value.trim() != value
                    || value.chars().any(char::is_control)
                {
                    return Err(scope.refusal());
                }
                origin = Some(crate::git::without_credentials(value));
            }
            "extensions.worktreeconfig" => {
                if matches!(scope, ConfigScope::Worktree) || worktree_config.is_some() {
                    return Err(scope.refusal());
                }
                worktree_config = Some(git_bool(value, !entry.contains('\n')).ok_or_else(|| scope.refusal())?);
            }
            "core.worktree" if matches!(scope, ConfigScope::Worktree) => return Err(scope.refusal()),
            "core.bare"
                if matches!(scope, ConfigScope::Worktree) && git_bool(value, !entry.contains('\n')) != Some(false) =>
            {
                return Err(scope.refusal());
            }
            _ => (),
        }
    }
    Ok(GitConfig {
        origin,
        worktree_config: worktree_config.unwrap_or(false),
    })
}

fn git_bool(value: &str, implicit: bool) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        "" => Some(implicit),
        _ => value.parse::<i64>().ok().map(|number| number != 0),
    }
}

fn git_config_entries(config: &str, scope: ConfigScope, git: &str) -> Result<String, GitLookupError> {
    if config.contains('\0') {
        return Err(scope.refusal());
    }
    // Give Git only the bounded bytes read through the checked directory descriptor.
    // The config parser needs no checkout, includes, inherited settings or network.
    let file = memfd_create(c"nexus-git-config", MFdFlags::MFD_CLOEXEC).map_err(io::Error::from)?;
    let mut input = File::from(file);
    input.write_all(config.as_bytes())?;
    input.rewind()?;
    let output = process::command(git)
        .args(["config", "--file", "-", "--no-includes", "--null", "--list"])
        .env_clear()
        .stdin(input)
        .stderr(Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => GitLookupError::Unsupported(GIT_REQUIRED),
            _ => error.into(),
        })?;
    if !output.status.success() {
        return Err(scope.refusal());
    }
    String::from_utf8(output.stdout).map_err(|_| scope.refusal())
}

fn verify_standalone_gitdir(control: &PinnedDirectory) -> io::Result<()> {
    let pinned = control.proc_path();
    // Linked worktree metadata must never become a standalone gitdir when its commondir disappears.
    let in_worktrees = pinned
        .canonicalize()?
        .parent()
        .is_some_and(|parent| parent.ends_with("worktrees"))
        && read_file(&pinned.join("../../HEAD"))?.is_some();
    if in_worktrees || read_file(&pinned.join("gitdir"))?.is_some() || read_file(&pinned.join("HEAD"))?.is_none() {
        return Err(invalid_metadata());
    }
    Ok(())
}

fn linked_common(
    control: &PinnedDirectory,
    checkout: &Path,
    dot_git: CwdIdentity,
    common: &str,
) -> io::Result<PinnedDirectory> {
    let pinned = control.proc_path();
    let common = PinnedDirectory::open(&pinned.join(common.trim()))?;
    let worktrees = PinnedDirectory::open(&common.proc_path().join("worktrees"))?;
    let control_parent = PinnedDirectory::open(&pinned.join(".."))?;
    let (backlink, _) = read_file(&pinned.join("gitdir"))?.ok_or_else(invalid_metadata)?;
    let backlink = pinned.join(backlink.trim()).canonicalize()?;
    let metadata = fs::symlink_metadata(&backlink)?;
    if control_parent.identity()? != worktrees.identity()?
        || backlink != checkout.join(".git")
        || !metadata.is_file()
        || CwdIdentity::of(&metadata) != dot_git
    {
        return Err(invalid_metadata());
    }
    Ok(common)
}

fn read_file(path: &Path) -> io::Result<Option<(String, File)>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid_metadata());
    }
    let mut content = String::new();
    (&file).take(GIT_METADATA_LIMIT + 1).read_to_string(&mut content)?;
    if content.len() as u64 > GIT_METADATA_LIMIT {
        return Err(invalid_metadata());
    }
    Ok(Some((content, file)))
}

fn invalid_metadata() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "The project Git metadata does not identify its registered checkout.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_trusted_git_has_an_install_prerequisite() {
        let fixture = tempfile::tempdir().expect("create fixture");
        let missing = fixture.path().join("git");
        let error = git_config_entries("", ConfigScope::Common, missing.to_str().expect("UTF-8 fixture"))
            .expect_err("Git must exist at the trusted path");
        assert!(matches!(error, GitLookupError::Unsupported(GIT_REQUIRED)));
    }
}
